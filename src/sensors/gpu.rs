//! GPU temperature + load for any graphics card, integrated included.
//!
//! Adapters are enumerated via DXGI (vendor-neutral): name, vendor id,
//! dedicated memory (discrete vs integrated heuristic) and LUID. The
//! gauge shows the user-selected adapter, or auto-picks discrete over
//! integrated. Temperature comes from the vendor library, dynamically
//! loaded so missing vendors are simply unavailable:
//! - NVIDIA: NVML (`nvml.dll`, System32 or the older NVSMI folder)
//! - AMD discrete + APU integrated: ADL (`atiadlxx.dll`, Overdrive6/N/5)
//! - Intel integrated + Arc: IGCL (`ControlLib.dll`, temperature sensors)
//! When the vendor library is missing or its read fails, temperature
//! falls back to the vendor-neutral WDDM perfdata query
//! (`D3DKMTQueryAdapterInfo` / `KMTQAITYPE_ADAPTERPERFDATA` in gdi32,
//! WDDM 2.4+) opened by the adapter's DXGI LUID. This is what makes an
//! Intel iGPU whose driver ships no `ControlLib.dll` (Mohamed's
//! UHD 630) report a temperature at all.
//! Load: PDH `\GPU Engine(*engtype_3D)\Utilization Percentage`, filtered
//! to the selected adapter's LUID — vendor-neutral, pure Win32. Vendor
//! utilization/activity is the fallback. Unavailable readings are `N/A`
//! with a logged reason, never faked.

use std::sync::{Arc, Mutex};

pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;

#[derive(Clone, Debug)]
pub struct AdapterInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_video_memory: u64,
    pub flags: u32,
    pub integrated: bool,
    /// DXGI adapter LUID (low, high) for PDH instance matching.
    pub luid: (u32, i32),
}

impl AdapterInfo {
    /// Vendor used for temperature dispatch. The adapter *name* wins over
    /// the reported vendor id: on Mohamed's GTX 750 Ti machine the gauge
    /// took the Intel IGCL path ("ControlLib.dll not found") even though
    /// the card is NVIDIA, so vendor-id-only dispatch is not trustworthy
    /// enough (misreported ids / virtual adapters / stale selection).
    /// A name that clearly says NVIDIA/GeForce/GTX/RTX always uses NVML,
    /// Radeon always ADL, Intel always IGCL; otherwise the DXGI vendor
    /// id decides.
    pub fn effective_vendor(&self) -> u32 {
        let n = self.name.to_lowercase();
        if n.contains("nvidia") || n.contains("geforce") || n.contains("gtx")
            || n.contains("rtx") || n.contains("quadro") || n.contains("tesla")
        {
            VENDOR_NVIDIA
        } else if n.contains("amd") || n.contains("radeon") || n.contains("ati ") {
            VENDOR_AMD
        } else if n.contains("intel") {
            VENDOR_INTEL
        } else {
            self.vendor_id
        }
    }

    fn known_vendor(&self) -> bool {
        matches!(self.effective_vendor(), VENDOR_NVIDIA | VENDOR_AMD | VENDOR_INTEL)
    }
}

pub struct Gpu {
    adapters: Vec<AdapterInfo>,
    selected_name: Arc<Mutex<Option<String>>>,
    nvml: Option<Nvml>,
    nvml_hint: Option<&'static str>,
    adl: Option<Adl>,
    adl_hint: Option<&'static str>,
    igcl: Option<Igcl>,
    igcl_hint: Option<&'static str>,
    next_retry: std::time::Instant,
    last_logged_selection: Option<String>,
    /// Last D3DKMT outcome logged, so the 3-second poll does not spam
    /// diagnostics.log with the same line forever.
    last_d3dkmt_log: Option<String>,
    #[cfg(windows)]
    pdh: Option<PdhGpuLoad>,
}

impl Gpu {
    pub fn new(selected_name: Arc<Mutex<Option<String>>>) -> Self {
        let adapters = enumerate_adapters();
        for a in &adapters {
            crate::diag::log(&format!(
                "gpu: adapter '{}' vendor_id={:#06x} effective_vendor={:#06x} device={:#06x} dedicated_mb={} flags={:#x} integrated={} luid=({:#x},{:#x})",
                a.name, a.vendor_id, a.effective_vendor(), a.device_id,
                a.dedicated_video_memory / (1024 * 1024), a.flags, a.integrated,
                a.luid.1 as u32, a.luid.0
            ));
            if a.effective_vendor() != a.vendor_id {
                crate::diag::log(&format!(
                    "gpu: adapter '{}' name/vendor-id mismatch; trusting the name",
                    a.name
                ));
            }
        }
        Self {
            adapters,
            selected_name,
            nvml: None,
            nvml_hint: None,
            adl: None,
            adl_hint: None,
            igcl: None,
            igcl_hint: None,
            next_retry: std::time::Instant::now(),
            last_logged_selection: None,
            last_d3dkmt_log: None,
            #[cfg(windows)]
            pdh: PdhGpuLoad::new(),
        }
    }

    pub fn adapters(&self) -> Vec<AdapterInfo> {
        self.adapters.clone()
    }

    /// The adapter the gauge currently shows: user selection if it still
    /// exists, else discrete preferred over integrated, else the first.
    pub fn selected(&self) -> Option<AdapterInfo> {
        let wanted = self
            .selected_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(name) = wanted {
            if let Some(a) = self.adapters.iter().find(|a| a.name == name) {
                return Some(a.clone());
            }
        }
        // Auto-pick: discrete known-vendor first (a real NVIDIA/AMD/Intel
        // card), then any discrete, then integrated known-vendor, then
        // whatever is first. This keeps a virtual/basic adapter that
        // slipped through enumeration from winning over the real card.
        self.adapters
            .iter()
            .find(|a| !a.integrated && a.known_vendor())
            .or_else(|| self.adapters.iter().find(|a| !a.integrated))
            .or_else(|| self.adapters.iter().find(|a| a.known_vendor()))
            .or_else(|| self.adapters.first())
            .cloned()
    }

    fn ensure_vendor_libs(&mut self) {
        if std::time::Instant::now() < self.next_retry {
            return;
        }
        self.next_retry = std::time::Instant::now() + std::time::Duration::from_secs(30);
        // Re-enumerate every 30 s so a card plugged in (eGPU, a monitor
        // switch that brings an iGPU back) shows up without a restart. An
        // empty enumeration keeps the previous list.
        let fresh = enumerate_adapters();
        if !fresh.is_empty() {
            let changed = fresh.len() != self.adapters.len()
                || fresh
                    .iter()
                    .zip(self.adapters.iter())
                    .any(|(a, b)| a.name != b.name || a.luid != b.luid);
            if changed {
                crate::diag::log(&format!(
                    "gpu: adapter list changed: {:?}",
                    fresh.iter().map(|a| a.name.clone()).collect::<Vec<_>>()
                ));
            }
            self.adapters = fresh;
        }
        // Load only the libraries some present adapter needs; retry
        // periodically so a driver installed later starts working.
        let has = |v: u32| self.adapters.iter().any(|a| a.effective_vendor() == v);
        if self.nvml.is_none() && (has(VENDOR_NVIDIA) || self.adapters.is_empty()) {
            match Nvml::load() {
                Ok(n) => {
                    self.nvml = Some(n);
                    self.nvml_hint = None;
                }
                Err(hint) => self.nvml_hint = Some(hint),
            }
        }
        if self.adl.is_none() && (has(VENDOR_AMD) || self.adapters.is_empty()) {
            match Adl::load() {
                Ok(a) => {
                    self.adl = Some(a);
                    self.adl_hint = None;
                }
                Err(hint) => self.adl_hint = Some(hint),
            }
        }
        if self.igcl.is_none() && (has(VENDOR_INTEL) || self.adapters.is_empty()) {
            match Igcl::load() {
                Ok(i) => {
                    self.igcl = Some(i);
                    self.igcl_hint = None;
                }
                Err(hint) => self.igcl_hint = Some(hint),
            }
        }
    }

    /// Temperature from one adapter: vendor library first, then the
    /// vendor-neutral D3DKMT perfdata query for that same adapter
    /// (matched by DXGI LUID) before giving up. The hint returned on
    /// total failure still names the vendor library, which is the more
    /// actionable message; D3DKMT status codes go to the diagnostics
    /// log.
    fn temperature_for_adapter(
        &mut self,
        adapter: &AdapterInfo,
    ) -> (Option<f32>, Option<&'static str>) {
        let (temp, hint) = self.vendor_temperature_for_adapter(adapter);
        if temp.is_some() {
            return (temp, None);
        }
        if let Some(t) = self.d3dkmt_temperature(adapter) {
            return (Some(t), None);
        }
        (None, hint)
    }

    /// Temperature from one adapter via its (effective) vendor library.
    fn vendor_temperature_for_adapter(
        &mut self,
        adapter: &AdapterInfo,
    ) -> (Option<f32>, Option<&'static str>) {
        match adapter.effective_vendor() {
            VENDOR_NVIDIA => match self.nvml.as_ref() {
                Some(n) => match n.temperature_for(&adapter.name) {
                    Some(t) => (Some(t), None),
                    None => (None, Some("NVML read failed")),
                },
                None => (None, self.nvml_hint.or(Some("nvml.dll not found"))),
            },
            VENDOR_AMD => match self.adl.as_mut() {
                Some(a) => match a.temperature_for(&adapter.name) {
                    Some(t) => (Some(t), None),
                    None => (None, Some("ADL read failed")),
                },
                None => (None, self.adl_hint.or(Some("atiadlxx.dll not found"))),
            },
            VENDOR_INTEL => match self.igcl.as_mut() {
                Some(i) => match i.temperature() {
                    Some(t) => (Some(t), None),
                    None => (None, Some("Intel temp unavailable")),
                },
                None => (None, self.igcl_hint.or(Some("ControlLib.dll not found"))),
            },
            _ => (None, Some("unsupported GPU vendor")),
        }
    }

    /// Vendor-neutral temperature via WDDM adapter perfdata.
    ///
    /// Opens the adapter by its DXGI LUID (`D3DKMTOpenAdapterFromLuid`)
    /// and queries `KMTQAITYPE_ADAPTERPERFDATA` (= 62 in d3dkmthk.h;
    /// verified against the windows crate's WDK bindings) into
    /// `D3DKMT_ADAPTER_PERFDATA`. Its `Temperature` field is in
    /// deci-Celsius (1 = 0.1 °C), the same unit Microsoft documents
    /// for `TemperatureMax`/`TemperatureWarning` in the companion
    /// `D3DKMT_ADAPTER_PERFDATACAPS` structure. Requires a WDDM 2.4+
    /// driver (Windows 10 1803+); older drivers return an error status
    /// and the gauge stays N/A. The raw value and every NTSTATUS are
    /// logged (on change only) so a still-N/A machine can be diagnosed
    /// from diagnostics.log alone.
    #[cfg(windows)]
    fn d3dkmt_temperature(&mut self, adapter: &AdapterInfo) -> Option<f32> {
        use windows::Win32::Foundation::LUID;
        use windows::Wdk::Graphics::Direct3D::{
            D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
            D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTER_PERFDATACAPS, D3DKMT_CLOSEADAPTER,
            D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, KMTQAITYPE_ADAPTERPERFDATA,
            KMTQAITYPE_ADAPTERPERFDATA_CAPS,
        };

        let log_once = |this: &mut Self, line: String| {
            if this.last_d3dkmt_log.as_deref() != Some(line.as_str()) {
                crate::diag::log(&line);
                this.last_d3dkmt_log = Some(line);
            }
        };

        // SAFETY: plain D3DKMT calls with stack-allocated, correctly
        // sized structs; the adapter handle is closed on every path.
        unsafe {
            let mut open = D3DKMT_OPENADAPTERFROMLUID {
                AdapterLuid: LUID {
                    LowPart: adapter.luid.0,
                    HighPart: adapter.luid.1,
                },
                hAdapter: 0,
            };
            let status = D3DKMTOpenAdapterFromLuid(&mut open);
            if status.0 < 0 || open.hAdapter == 0 {
                log_once(
                    self,
                    format!(
                        "gpu: D3DKMT open by LUID failed for '{}' status={:#010x}",
                        adapter.name, status.0 as u32
                    ),
                );
                return None;
            }
            // This adapter's own sensor ceiling (deci-Celsius) from
            // KMTQAITYPE_ADAPTERPERFDATA_CAPS, so a reading is judged
            // against the card's range instead of a fixed 125 °C guess.
            // A failed caps query keeps the fixed bound.
            let mut caps = D3DKMT_ADAPTER_PERFDATACAPS {
                PhysicalAdapterIndex: 0,
                ..Default::default()
            };
            let mut caps_query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: open.hAdapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA_CAPS,
                pPrivateDriverData: &mut caps as *mut _ as *mut core::ffi::c_void,
                PrivateDriverDataSize: core::mem::size_of::<D3DKMT_ADAPTER_PERFDATACAPS>() as u32,
            };
            let caps_ok = D3DKMTQueryAdapterInfo(&mut caps_query).0 >= 0;
            let ceiling = if caps_ok && caps.TemperatureMax > 0 {
                caps.TemperatureMax as f32 / 10.0
            } else {
                125.0
            };
            let mut perf = D3DKMT_ADAPTER_PERFDATA {
                PhysicalAdapterIndex: 0,
                ..Default::default()
            };
            let mut query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: open.hAdapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA,
                pPrivateDriverData: &mut perf as *mut _ as *mut core::ffi::c_void,
                PrivateDriverDataSize: core::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
            };
            let status = D3DKMTQueryAdapterInfo(&mut query);
            let close = D3DKMT_CLOSEADAPTER {
                hAdapter: open.hAdapter,
            };
            let _ = D3DKMTCloseAdapter(&close);
            if status.0 < 0 {
                log_once(
                    self,
                    format!(
                        "gpu: D3DKMT ADAPTERPERFDATA query failed for '{}' status={:#010x}",
                        adapter.name, status.0 as u32
                    ),
                );
                return None;
            }
            let raw = perf.Temperature;
            let celsius = raw as f32 / 10.0;
            if !(celsius > 0.0 && celsius <= ceiling) {
                log_once(
                    self,
                    format!(
                        "gpu: D3DKMT temperature for '{}' raw={raw} deci-C out of range, ignoring",
                        adapter.name
                    ),
                );
                return None;
            }
            log_once(
                self,
                format!(
                    "gpu: D3DKMT temperature for '{}' raw={raw} deci-C = {celsius:.1}C",
                    adapter.name
                ),
            );
            Some(celsius)
        }
    }

    #[cfg(not(windows))]
    fn d3dkmt_temperature(&mut self, _adapter: &AdapterInfo) -> Option<f32> {
        None
    }

    pub fn temperature(&mut self) -> (Option<f32>, Option<&'static str>) {
        self.ensure_vendor_libs();
        let Some(adapter) = self.selected() else {
            // No DXGI adapters (or not Windows): fall back to any vendor
            // library that loaded, else explain.
            if let Some(n) = self.nvml.as_ref() {
                if let Some(t) = n.temperature() {
                    return (Some(t), None);
                }
            }
            if let Some(a) = self.adl.as_mut() {
                if let Some(t) = a.temperature_for("") {
                    return (Some(t), None);
                }
            }
            if let Some(i) = self.igcl.as_mut() {
                if let Some(t) = i.temperature() {
                    return (Some(t), None);
                }
            }
            return (None, Some("no graphics adapter found"));
        };
        let selection_key = format!(
            "{}|{:#06x}|{:#06x}",
            adapter.name,
            adapter.vendor_id,
            adapter.effective_vendor()
        );
        if self.last_logged_selection.as_deref() != Some(selection_key.as_str()) {
            crate::diag::log(&format!(
                "gpu: selected '{}' vendor_id={:#06x} effective_vendor={:#06x} integrated={}",
                adapter.name,
                adapter.vendor_id,
                adapter.effective_vendor(),
                adapter.integrated
            ));
            self.last_logged_selection = Some(selection_key);
        }
        let (temp, hint) = self.temperature_for_adapter(&adapter);
        if temp.is_some() {
            return (temp, None);
        }
        // A selected adapter that is a recognisable GPU keeps its N/A and
        // its reason: showing another card's temperature while the menu
        // names this one would mislabel the reading.
        if adapter.known_vendor() {
            return (None, hint);
        }
        // The selected adapter is not a recognisable GPU (virtual, basic or
        // misreported): try the other adapters (discrete first) before
        // giving up, so one misdetected adapter cannot blank the gauge
        // while a real card is present. The hint shown still names the
        // selected adapter's library.
        let mut others: Vec<AdapterInfo> = self
            .adapters
            .iter()
            .filter(|a| a.name != adapter.name || a.luid != adapter.luid)
            .cloned()
            .collect();
        others.sort_by_key(|a| a.integrated);
        for other in &others {
            let (t, _) = self.temperature_for_adapter(other);
            if let Some(t) = t {
                crate::diag::log(&format!(
                    "gpu: temp fallback: selected '{}' failed ({:?}), using '{}'",
                    adapter.name, hint, other.name
                ));
                return (Some(t), None);
            }
        }
        (None, hint)
    }

    pub fn load(&mut self) -> Option<f32> {
        self.ensure_vendor_libs();
        let adapter = self.selected();
        // The vendor counters are per-device, so the load has to be read
        // from the adapter whose temperature is on screen.
        let adapter_name = adapter.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        let mut pdh_value = None;
        #[cfg(windows)]
        if let Some(pdh) = self.pdh.as_mut() {
            pdh_value = pdh.read(adapter.as_ref().map(|a| a.luid));
        }
        let vendor_value = match adapter.as_ref().map(|a| a.effective_vendor()) {
            Some(VENDOR_AMD) => self.adl.as_mut().and_then(|a| a.activity_for(&adapter_name)),
            Some(VENDOR_NVIDIA) => self
                .nvml
                .as_ref()
                .and_then(|n| n.utilization_for(&adapter_name)),
            _ => None,
        };
        // PDH filtered to the wrong LUID reads a flat 0% while the card
        // is busy; the vendor counter is the floor. Both are real
        // readings of the same card, so taking the max cannot invent
        // load that is not there beyond counter sampling differences.
        match (pdh_value, vendor_value) {
            (Some(p), Some(v)) => Some(p.max(v)),
            (Some(p), None) => Some(p),
            (None, v) => v,
        }
    }
}

/// DXGI adapter enumeration (Windows). Integrated heuristic: under
/// 512 MiB of dedicated video memory (APUs/iGPUs report a small carve-out
/// or none; discrete cards report gigabytes).
#[cfg(windows)]
fn enumerate_adapters() -> Vec<AdapterInfo> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    let mut out = Vec::new();
    // SAFETY: standard DXGI factory/adapter enumeration; COM objects are
    // reference-counted by the windows crate wrappers.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            crate::diag::log("gpu: CreateDXGIFactory1 failed");
            return out;
        };
        for index in 0..16 {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            // Skip software/virtual adapters: Microsoft Basic/Remote
            // (vendor 0x1414), DXGI_ADAPTER_FLAG_SOFTWARE (0x2). They have
            // no temperature sensor and must never be auto-picked.
            let software = desc.Flags & 0x2 != 0
                || desc.VendorId == 0x1414
                || name.contains("Microsoft Basic")
                || name.contains("Microsoft Remote")
                || name.contains("Remote Display");
            if name.is_empty() || software {
                crate::diag::log(&format!(
                    "gpu: skipping software/virtual adapter '{name}' vendor={:#06x} flags={:#x}",
                    desc.VendorId, desc.Flags
                ));
                continue;
            }
            out.push(AdapterInfo {
                name,
                vendor_id: desc.VendorId,
                device_id: desc.DeviceId,
                dedicated_video_memory: desc.DedicatedVideoMemory as u64,
                flags: desc.Flags,
                integrated: desc.DedicatedVideoMemory < 512 * 1024 * 1024,
                luid: (desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart),
            });
        }
    }
    out
}

#[cfg(not(windows))]
fn enumerate_adapters() -> Vec<AdapterInfo> {
    Vec::new()
}

// ---------------------------------------------------------------- NVML ---

type NvmlReturn = i32; // 0 = NVML_SUCCESS
type NvmlDevice = *mut core::ffi::c_void;

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

struct Nvml {
    _lib: libloading::Library,
    /// (device handle, name) per NVML device, for adapter matching.
    devices: Vec<(NvmlDevice, String)>,
    get_temperature: unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn,
    get_utilization: unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn,
}

// The handle/functions are only used from the single sensor thread.
unsafe impl Send for Nvml {}

impl Nvml {
    /// Candidate nvml.dll locations. A bare `nvml.dll` search only finds
    /// the DCH-driver copy in System32; standard/older drivers (e.g. the
    /// last Kepler drivers for a GTX 750 Ti) keep it in the NVSMI folder,
    /// which is not on the DLL search path — that is the most likely
    /// reason GPU temperature was N/A on the target machine while PDH
    /// load worked. NVIDIA documents both locations and says to
    /// LoadLibrary with the full path.
    fn candidate_paths() -> Vec<std::path::PathBuf> {
        use std::path::PathBuf;
        let mut paths = vec![PathBuf::from("nvml.dll")];
        if let Some(root) = std::env::var_os("SystemRoot") {
            paths.push(PathBuf::from(root).join("System32").join("nvml.dll"));
        }
        for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                paths.push(
                    PathBuf::from(dir)
                        .join("NVIDIA Corporation")
                        .join("NVSMI")
                        .join("nvml.dll"),
                );
            }
        }
        paths.push(PathBuf::from(
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        ));
        paths.dedup();
        paths
    }

    fn load() -> Result<Self, &'static str> {
        let mut last_hint = "nvml.dll not found";
        for path in Self::candidate_paths() {
            match Self::load_from(&path) {
                Ok(nvml) => {
                    crate::diag::log(&format!("gpu: NVML loaded from {}", path.display()));
                    return Ok(nvml);
                }
                Err(hint) => {
                    crate::diag::log(&format!(
                        "gpu: NVML load failed at {} ({hint})",
                        path.display()
                    ));
                    last_hint = hint;
                }
            }
        }
        Err(last_hint)
    }

    fn load_from(path: &std::path::Path) -> Result<Self, &'static str> {
        // SAFETY: loading the driver-provided NVML library; every symbol is
        // resolved and null-checked before use, and signatures follow the
        // public NVML API.
        unsafe {
            let lib = libloading::Library::new(path).map_err(|_| "nvml.dll not found")?;
            // Older drivers export the unversioned names only.
            let init: libloading::Symbol<unsafe extern "C" fn() -> NvmlReturn> = lib
                .get(b"nvmlInit_v2\0")
                .or_else(|_| lib.get(b"nvmlInit\0"))
                .map_err(|_| "NVML init missing")?;
            let rc = init();
            if rc != 0 {
                crate::diag::log(&format!("gpu: nvmlInit rc={rc}"));
                return Err("NVML init failed");
            }
            let get_handle: libloading::Symbol<
                unsafe extern "C" fn(u32, *mut NvmlDevice) -> NvmlReturn,
            > = lib
                .get(b"nvmlDeviceGetHandleByIndex_v2\0")
                .or_else(|_| lib.get(b"nvmlDeviceGetHandleByIndex\0"))
                .map_err(|_| "NVML device API missing")?;
            let get_name = lib
                .get::<unsafe extern "C" fn(NvmlDevice, *mut u8, u32) -> NvmlReturn>(
                    b"nvmlDeviceGetName\0",
                )
                .map(|s| *s)
                .ok();
            let mut devices = Vec::new();
            for index in 0..8 {
                let mut device: NvmlDevice = core::ptr::null_mut();
                let rc = get_handle(index, &mut device);
                if rc != 0 || device.is_null() {
                    if index == 0 {
                        crate::diag::log(&format!("gpu: nvmlDeviceGetHandleByIndex rc={rc}"));
                    }
                    break;
                }
                let mut name = String::new();
                if let Some(get_name) = get_name {
                    let mut buf = [0u8; 96];
                    if get_name(device, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                        name = String::from_utf8_lossy(&buf)
                            .trim_end_matches('\0')
                            .trim()
                            .to_owned();
                    }
                }
                crate::diag::log(&format!("gpu: NVML device {index} '{name}'"));
                devices.push((device, name));
            }
            if devices.is_empty() {
                return Err("no NVML device");
            }
            let get_temperature = *lib
                .get::<unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn>(
                    b"nvmlDeviceGetTemperature\0",
                )
                .map_err(|_| "NVML temp API missing")?;
            let get_utilization = *lib
                .get::<unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn>(
                    b"nvmlDeviceGetUtilizationRates\0",
                )
                .map_err(|_| "NVML util API missing")?;
            Ok(Self {
                _lib: lib,
                devices,
                get_temperature,
                get_utilization,
            })
        }
    }

    fn device_for(&self, adapter_name: &str) -> NvmlDevice {
        // DXGI and NVML names differ slightly ("NVIDIA GeForce GTX 750 Ti"
        // vs "GeForce GTX 750 Ti"); match on the model part, else first.
        let model = adapter_name
            .trim_start_matches("NVIDIA ")
            .trim()
            .to_lowercase();
        for (device, name) in &self.devices {
            if !name.is_empty() && name.to_lowercase().contains(&model) {
                return *device;
            }
        }
        self.devices[0].0
    }

    fn temperature(&self) -> Option<f32> {
        self.temperature_for("")
    }

    fn temperature_for(&self, adapter_name: &str) -> Option<f32> {
        let mut temp: u32 = 0;
        // Sensor type 0 = NVML_TEMPERATURE_GPU.
        let rc = unsafe { (self.get_temperature)(self.device_for(adapter_name), 0, &mut temp) };
        if rc != 0 {
            crate::diag::log(&format!("gpu: nvmlDeviceGetTemperature rc={rc}"));
            return None;
        }
        Some(temp as f32)
    }

    fn utilization_for(&self, adapter_name: &str) -> Option<f32> {
        // Same device the temperature is read from. Reading devices[0]
        // unconditionally paired one card's temperature with another
        // card's load on multi-GPU machines.
        let mut util = NvmlUtilization { gpu: 0, memory: 0 };
        let rc = unsafe { (self.get_utilization)(self.device_for(adapter_name), &mut util) };
        if rc != 0 {
            crate::diag::log(&format!("gpu: nvmlDeviceGetUtilizationRates rc={rc}"));
            return None;
        }
        Some((util.gpu as f32).clamp(0.0, 100.0))
    }
}

// ----------------------------------------------------------------- PDH ---

#[cfg(windows)]
struct PdhGpuLoad {
    query: windows::Win32::System::Performance::PDH_HQUERY,
    counter: windows::Win32::System::Performance::PDH_HCOUNTER,
    primed: bool,
    logged_instances: bool,
}

#[cfg(windows)]
impl PdhGpuLoad {
    fn new() -> Option<Self> {
        use windows::core::PCWSTR;
        use windows::Win32::System::Performance::{
            PdhAddEnglishCounterW, PdhOpenQueryW, PDH_HCOUNTER, PDH_HQUERY,
        };

        let mut query = PDH_HQUERY::default();
        // SAFETY: standard PDH query setup; handles kept for process life.
        let rc = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        if rc != 0 {
            return None;
        }
        let path: Vec<u16> = "\\GPU Engine(*engtype_3D)\\Utilization Percentage\0"
            .encode_utf16()
            .collect();
        let mut counter = PDH_HCOUNTER::default();
        let rc = unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) };
        if rc != 0 {
            return None;
        }
        Some(Self {
            query,
            counter,
            primed: false,
            logged_instances: false,
        })
    }

    fn read(&mut self, luid: Option<(u32, i32)>) -> Option<f32> {
        use windows::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W,
            PDH_FMT_DOUBLE,
        };

        // SAFETY: query/counter created in `new`; buffer sized by PDH via
        // the two-call pattern below.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            if !self.primed {
                // Rate counters need two samples.
                self.primed = true;
                return None;
            }
            let mut buf_len: u32 = 0;
            let mut count: u32 = 0;
            // First call reports the required buffer size (PDH_MORE_DATA).
            let _ = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_len,
                &mut count,
                None,
            );
            if buf_len == 0 {
                return None;
            }
            let mut buf = vec![0u8; buf_len as usize];
            let rc = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_len,
                &mut count,
                Some(buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
            );
            if rc != 0 {
                return None;
            }
            let items = core::slice::from_raw_parts(
                buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
                count as usize,
            );
            // Instance names look like
            // pid_1234_luid_0x00000000_0x0000ABCD_phys_0_eng_0_engtype_3D;
            // sum only the selected adapter's engines so an iGPU + dGPU
            // machine shows the chosen card, not both added together.
            // Parse the luid_0xHIGH_0xLOW segments numerically instead of
            // string-matching a zero-padded form: instance naming width
            // varies between Windows builds, and a missed match silently
            // summed every adapter (or, with the old fallback, looked
            // like a flat 0% for the selected card).
            let parse_luid = |name: &str| -> Option<(u32, u32)> {
                let parts: Vec<&str> = name.split('_').collect();
                let pos = parts.iter().position(|p| *p == "luid")?;
                let high = u32::from_str_radix(
                    parts.get(pos + 1)?.trim_start_matches("0x"),
                    16,
                )
                .ok()?;
                let low = u32::from_str_radix(
                    parts.get(pos + 2)?.trim_start_matches("0x"),
                    16,
                )
                .ok()?;
                Some((high, low))
            };
            let mut matched = 0usize;
            let mut total = 0f64;
            let mut fallback = 0f64;
            for item in items {
                let value = item.FmtValue.Anonymous.doubleValue;
                fallback += value;
                if let Some((low, high)) = luid {
                    let name = item.szName.to_string().unwrap_or_default().to_lowercase();
                    if parse_luid(&name) == Some((high as u32, low)) {
                        matched += 1;
                        total += value;
                    }
                }
            }
            if !self.logged_instances {
                self.logged_instances = true;
                crate::diag::log(&format!(
                    "gpu: PDH instances={} matched_selected_luid={} luid={:?}",
                    count, matched, luid
                ));
            }
            if luid.is_some() && matched == 0 {
                // No PDH instances for the selected adapter: summing the
                // other adapters here would report a different card's load
                // as this card's. Report nothing and let the vendor counter
                // or N/A decide instead.
                crate::diag::log(
                    "gpu: PDH has no instances for the selected adapter LUID; not summing other adapters",
                );
                return None;
            } else if luid.is_none() {
                // No adapter selected at all: the total is the only reading.
                total = fallback;
            }
            Some((total as f32).clamp(0.0, 100.0))
        }
    }
}

// ----------------------------------------------------------------- ADL ---
// AMD Display Library (atiadlxx.dll, shipped with the AMD driver; covers
// discrete Radeon and APU integrated graphics). Temperature via
// Overdrive6, then OverdriveN, then Overdrive5 — whichever the hardware
// generation supports. Activity via Overdrive5 as PDH fallback.
// Implemented from the public ADL SDK signatures; not yet verified on
// AMD hardware (none available here), failures log and show N/A.

type AdlContext = *mut core::ffi::c_void;
type AdlMalloc = unsafe extern "C" fn(i32) -> *mut core::ffi::c_void;

/// The CRT's own `malloc`, resolved once. ADL allocates through this
/// callback and releases the block with its CRT `free`, so the memory has
/// to come from a CRT heap: Rust's global allocator is not the CRT heap,
/// and a CRT `free` on a Rust allocation is undefined behaviour (which is
/// what the previous `alloc_zeroed` callback did). The ADL SDK sample
/// hands ADL plain `malloc` for exactly this reason.
type CrtMalloc = unsafe extern "C" fn(usize) -> *mut core::ffi::c_void;

fn crt_malloc_fn() -> Option<CrtMalloc> {
    static MALLOC: std::sync::OnceLock<Option<CrtMalloc>> = std::sync::OnceLock::new();
    *MALLOC.get_or_init(|| {
        for dll in ["ucrtbase.dll", "msvcrt.dll"] {
            // SAFETY: loading the process-wide C runtime and taking its
            // malloc symbol; the library stays loaded for the process
            // lifetime because ADL may free this memory at any time.
            if let Ok(lib) = unsafe { libloading::Library::new(dll) } {
                if let Ok(f) = unsafe { lib.get::<CrtMalloc>(b"malloc\0") } {
                    let f = *f;
                    std::mem::forget(lib);
                    crate::diag::log(&format!("gpu: ADL allocator uses {dll}!malloc"));
                    return Some(f);
                }
            }
        }
        crate::diag::log("gpu: no CRT malloc found; ADL will not be used");
        None
    })
}

unsafe extern "C" fn adl_malloc(size: i32) -> *mut core::ffi::c_void {
    if size <= 0 {
        return core::ptr::null_mut();
    }
    match crt_malloc_fn() {
        Some(f) => unsafe { f(size as usize) },
        // No CRT to borrow: hand ADL a null pointer so its init fails with
        // a logged reason instead of memory it cannot legally free.
        None => core::ptr::null_mut(),
    }
}

/// Public ADL AdapterInfo layout (adl_structures.h).
#[repr(C)]
struct AdlAdapterInfo {
    i_size: i32,
    i_adapter_index: i32,
    str_udid: [u8; 256],
    i_bus_number: i32,
    i_device_number: i32,
    i_function_number: i32,
    i_vendor_id: i32,
    str_adapter_name: [u8; 256],
    str_display_name: [u8; 256],
    i_present: i32,
    i_exist: i32,
    str_driver_path: [u8; 256],
    str_driver_path_ext: [u8; 256],
    str_pnp_string: [u8; 256],
    i_os_display_index: i32,
}

#[repr(C)]
struct AdlTemperature {
    i_size: i32,
    i_temperature: i32, // millidegrees Celsius
}

#[repr(C)]
#[derive(Default)]
struct AdlPmActivity {
    i_size: i32,
    i_engine_clock: i32,
    i_memory_clock: i32,
    i_vddc: i32,
    i_activity_percent: i32,
    i_current_performance_level: i32,
    i_current_bus_speed: i32,
    i_current_bus_lanes: i32,
    i_maximum_bus_lanes: i32,
    i_reserved: i32,
}

struct Adl {
    _lib: libloading::Library,
    context: AdlContext,
    /// (adapter index, name) for present AMD adapters.
    adapters: Vec<(i32, String)>,
    overdrive6_temp: Option<unsafe extern "C" fn(AdlContext, i32, *mut i32) -> i32>,
    overdrive_n_temp: Option<unsafe extern "C" fn(AdlContext, i32, i32, *mut i32) -> i32>,
    overdrive5_temp: Option<unsafe extern "C" fn(i32, i32, *mut AdlTemperature) -> i32>,
    overdrive5_activity: Option<unsafe extern "C" fn(i32, *mut AdlPmActivity) -> i32>,
    destroy: Option<unsafe extern "C" fn(AdlContext) -> i32>,
}

// Only used from the single sensor thread.
unsafe impl Send for Adl {}

impl Adl {
    fn load() -> Result<Self, &'static str> {
        unsafe {
            let mut lib = None;
            for name in ["atiadlxx.dll", "atiadlxy.dll"] {
                if let Ok(l) = libloading::Library::new(name) {
                    lib = Some(l);
                    break;
                }
            }
            let lib = lib.ok_or("atiadlxx.dll not found")?;
            let create: libloading::Symbol<
                unsafe extern "C" fn(AdlMalloc, i32, *mut AdlContext) -> i32,
            > = lib
                .get(b"ADL2_Main_Control_Create\0")
                .map_err(|_| "ADL init missing")?;
            let mut context: AdlContext = core::ptr::null_mut();
            let rc = create(adl_malloc, 1, &mut context);
            if rc != 0 || context.is_null() {
                crate::diag::log(&format!("gpu: ADL2_Main_Control_Create rc={rc}"));
                return Err("ADL init failed");
            }
            let number: libloading::Symbol<unsafe extern "C" fn(AdlContext, *mut i32) -> i32> = lib
                .get(b"ADL2_Adapter_NumberOfAdapters_Get\0")
                .map_err(|_| "ADL adapter API missing")?;
            let mut count: i32 = 0;
            if number(context, &mut count) != 0 || count <= 0 {
                return Err("no ADL adapter");
            }
            let info_get: libloading::Symbol<
                unsafe extern "C" fn(AdlContext, *mut AdlAdapterInfo, i32) -> i32,
            > = lib
                .get(b"ADL2_Adapter_AdapterInfo_Get\0")
                .map_err(|_| "ADL adapter API missing")?;
            let mut infos: Vec<AdlAdapterInfo> =
                (0..count).map(|_| core::mem::zeroed()).collect();
            for info in &mut infos {
                info.i_size = core::mem::size_of::<AdlAdapterInfo>() as i32;
            }
            let rc = info_get(
                context,
                infos.as_mut_ptr(),
                (core::mem::size_of::<AdlAdapterInfo>() * count as usize) as i32,
            );
            let mut adapters = Vec::new();
            if rc == 0 {
                for info in &infos {
                    if info.i_exist == 0 {
                        continue;
                    }
                    let name = String::from_utf8_lossy(&info.str_adapter_name)
                        .trim_end_matches('\0')
                        .trim()
                        .to_owned();
                    crate::diag::log(&format!(
                        "gpu: ADL adapter {} '{name}' present={}",
                        info.i_adapter_index, info.i_present
                    ));
                    adapters.push((info.i_adapter_index, name));
                }
            } else {
                crate::diag::log(&format!("gpu: ADL2_Adapter_AdapterInfo_Get rc={rc}"));
                adapters = (0..count).map(|i| (i, String::new())).collect();
            }
            if adapters.is_empty() {
                return Err("no ADL adapter");
            }
            Ok(Self {
                overdrive6_temp: lib
                    .get(b"ADL2_Overdrive6_Temperature_Get\0")
                    .map(|s| *s)
                    .ok(),
                overdrive_n_temp: lib
                    .get(b"ADL2_OverdriveN_Temperature_Get\0")
                    .map(|s| *s)
                    .ok(),
                overdrive5_temp: lib
                    .get(b"ADL_Overdrive5_Temperature_Get\0")
                    .map(|s| *s)
                    .ok(),
                overdrive5_activity: lib
                    .get(b"ADL_Overdrive5_CurrentActivity_Get\0")
                    .map(|s| *s)
                    .ok(),
                destroy: lib.get(b"ADL2_Main_Control_Destroy\0").map(|s| *s).ok(),
                _lib: lib,
                context,
                adapters,
            })
        }
    }

    fn index_for(&self, adapter_name: &str) -> i32 {
        let wanted = adapter_name.to_lowercase();
        for (index, name) in &self.adapters {
            if !name.is_empty()
                && (wanted.contains(&name.to_lowercase()) || name.to_lowercase().contains(&wanted))
            {
                return *index;
            }
        }
        self.adapters[0].0
    }

    fn temperature_for(&mut self, adapter_name: &str) -> Option<f32> {
        let index = self.index_for(adapter_name);
        unsafe {
            if let Some(f) = self.overdrive6_temp {
                let mut milli: i32 = 0;
                let rc = f(self.context, index, &mut milli);
                if rc == 0 && milli > 0 {
                    return Some(milli as f32 / 1000.0);
                }
                crate::diag::log(&format!("gpu: ADL Overdrive6 temp rc={rc}"));
            }
            if let Some(f) = self.overdrive_n_temp {
                // Sensor type 1 = edge temperature.
                let mut milli: i32 = 0;
                let rc = f(self.context, index, 1, &mut milli);
                if rc == 0 && milli > 0 {
                    return Some(milli as f32 / 1000.0);
                }
                crate::diag::log(&format!("gpu: ADL OverdriveN temp rc={rc}"));
            }
            if let Some(f) = self.overdrive5_temp {
                let mut temp = AdlTemperature {
                    i_size: core::mem::size_of::<AdlTemperature>() as i32,
                    i_temperature: 0,
                };
                let rc = f(index, 0, &mut temp);
                if rc == 0 && temp.i_temperature > 0 {
                    return Some(temp.i_temperature as f32 / 1000.0);
                }
                crate::diag::log(&format!("gpu: ADL Overdrive5 temp rc={rc}"));
            }
        }
        None
    }

    fn activity_for(&mut self, adapter_name: &str) -> Option<f32> {
        let f = self.overdrive5_activity?;
        // Same adapter index the temperature uses, not adapters[0].
        let index = self.index_for(adapter_name);
        let mut activity = AdlPmActivity {
            i_size: core::mem::size_of::<AdlPmActivity>() as i32,
            ..Default::default()
        };
        let rc = unsafe { f(index, &mut activity) };
        (rc == 0).then_some((activity.i_activity_percent as f32).clamp(0.0, 100.0))
    }
}

impl Drop for Adl {
    fn drop(&mut self) {
        if let Some(destroy) = self.destroy {
            unsafe { destroy(self.context) };
        }
    }
}

// ---------------------------------------------------------------- IGCL ---
// Intel Graphics Control Library (ControlLib.dll, shipped with Intel
// graphics drivers; integrated and Arc). Temperature via the enumerated
// temperature sensors. Struct layouts follow igcl_api.h; unverified on
// Intel hardware here — any failure logs and shows N/A, load still works
// via PDH.

type CtlHandle = *mut core::ffi::c_void;

#[repr(C)]
struct CtlVersionInfo {
    major: u16,
    minor: u16,
}

#[repr(C)]
struct CtlInitArgs {
    size: u32,
    version: u8,
    app_version: CtlVersionInfo,
    flags: u32,
}

#[repr(C)]
struct CtlTempProperties {
    size: u32,
    version: u8,
    sensor_type: u32, // 0 = global, 1 = GPU, 2 = memory
    max_temperature: f64,
}

struct Igcl {
    _lib: libloading::Library,
    api: CtlHandle,
    devices: Vec<CtlHandle>,
    enum_temp_sensors: unsafe extern "C" fn(CtlHandle, *mut u32, *mut CtlHandle) -> i32,
    temp_properties: Option<unsafe extern "C" fn(CtlHandle, *mut CtlTempProperties) -> i32>,
    temp_state: unsafe extern "C" fn(CtlHandle, *mut f64) -> i32,
    close: Option<unsafe extern "C" fn(CtlHandle) -> i32>,
}

unsafe impl Send for Igcl {}

impl Igcl {
    fn load() -> Result<Self, &'static str> {
        unsafe {
            let mut lib = None;
            let mut candidates = vec![std::path::PathBuf::from("ControlLib.dll")];
            if let Some(root) = std::env::var_os("SystemRoot") {
                candidates.push(
                    std::path::PathBuf::from(root)
                        .join("System32")
                        .join("ControlLib.dll"),
                );
            }
            for path in candidates {
                if let Ok(l) = libloading::Library::new(&path) {
                    crate::diag::log(&format!("gpu: IGCL loaded from {}", path.display()));
                    lib = Some(l);
                    break;
                }
            }
            let lib = lib.ok_or("ControlLib.dll not found")?;
            let init: libloading::Symbol<
                unsafe extern "C" fn(*mut CtlInitArgs, *mut CtlHandle) -> i32,
            > = lib.get(b"ctlInit\0").map_err(|_| "IGCL init missing")?;
            // CTL_INIT_FLAG_USE_LEVEL_ZERO = 1: required for telemetry.
            let mut args = CtlInitArgs {
                size: core::mem::size_of::<CtlInitArgs>() as u32,
                version: 0,
                app_version: CtlVersionInfo { major: 1, minor: 0 },
                flags: 1,
            };
            let mut api: CtlHandle = core::ptr::null_mut();
            let rc = init(&mut args, &mut api);
            if rc != 0 || api.is_null() {
                crate::diag::log(&format!("gpu: ctlInit rc={rc}"));
                return Err("IGCL init failed");
            }
            let enumerate: libloading::Symbol<
                unsafe extern "C" fn(CtlHandle, *mut u32, *mut CtlHandle) -> i32,
            > = lib
                .get(b"ctlEnumerateDevices\0")
                .map_err(|_| "IGCL enumerate missing")?;
            let mut count: u32 = 0;
            if enumerate(api, &mut count, core::ptr::null_mut()) != 0 || count == 0 {
                return Err("no IGCL device");
            }
            let mut devices = vec![core::ptr::null_mut(); count as usize];
            if enumerate(api, &mut count, devices.as_mut_ptr()) != 0 {
                return Err("no IGCL device");
            }
            devices.retain(|d| !d.is_null());
            if devices.is_empty() {
                return Err("no IGCL device");
            }
            crate::diag::log(&format!("gpu: IGCL {} device(s)", devices.len()));
            Ok(Self {
                enum_temp_sensors: *lib
                    .get(b"ctlEnumTemperatureSensors\0")
                    .map_err(|_| "IGCL temp API missing")?,
                temp_properties: lib.get(b"ctlTemperatureGetProperties\0").map(|s| *s).ok(),
                temp_state: *lib
                    .get(b"ctlTemperatureGetState\0")
                    .map_err(|_| "IGCL temp API missing")?,
                close: lib.get(b"ctlClose\0").map(|s| *s).ok(),
                _lib: lib,
                api,
                devices,
            })
        }
    }

    fn temperature(&mut self) -> Option<f32> {
        // First device/sensor reporting a plausible GPU temperature.
        // (Matching IGCL devices to DXGI names needs the full adapter
        // properties struct; with one Intel adapter — the common iGPU
        // case — order matching is exact.)
        unsafe {
            for device in &self.devices {
                let mut count: u32 = 0;
                if (self.enum_temp_sensors)(*device, &mut count, core::ptr::null_mut()) != 0
                    || count == 0
                {
                    continue;
                }
                let mut sensors = vec![core::ptr::null_mut(); count as usize];
                if (self.enum_temp_sensors)(*device, &mut count, sensors.as_mut_ptr()) != 0 {
                    continue;
                }
                for sensor in sensors {
                    if sensor.is_null() {
                        continue;
                    }
                    if let Some(props_fn) = self.temp_properties {
                        let mut props = CtlTempProperties {
                            size: core::mem::size_of::<CtlTempProperties>() as u32,
                            version: 0,
                            sensor_type: 0,
                            max_temperature: 0.0,
                        };
                        // Prefer GPU/global sensors over memory sensors.
                        if props_fn(sensor, &mut props) == 0 && props.sensor_type == 2 {
                            continue;
                        }
                    }
                    let mut temp: f64 = 0.0;
                    let rc = (self.temp_state)(sensor, &mut temp);
                    if rc == 0 && temp > 0.0 && temp <= 130.0 {
                        return Some(temp as f32);
                    }
                    crate::diag::log(&format!("gpu: ctlTemperatureGetState rc={rc}"));
                }
            }
        }
        None
    }
}

impl Drop for Igcl {
    fn drop(&mut self) {
        if let Some(close) = self.close {
            unsafe { close(self.api) };
        }
    }
            }
