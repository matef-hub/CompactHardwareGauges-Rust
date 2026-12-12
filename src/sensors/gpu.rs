//! GPU temperature + load.
//!
//! Temperature: NVML (`nvml.dll`, shipped with the NVIDIA driver) loaded
//! dynamically, so machines without NVIDIA hardware simply get `N/A`.
//! AMD ADL (`atiadlxx.dll`) is the equivalent path and is stubbed with the
//! same shape — it needs a Windows + AMD machine to verify, so it returns
//! `None` for now rather than guessing.
//!
//! Load: PDH `\GPU Engine(*engtype_3D)\Utilization Percentage` summed over
//! engines — vendor-neutral (NVIDIA/AMD/Intel), pure Win32. Falls back to
//! NVML utilization if PDH is unavailable.

pub struct Gpu {
    nvml: Option<Nvml>,
    #[cfg(windows)]
    pdh: Option<PdhGpuLoad>,
}

impl Gpu {
    pub fn new() -> Self {
        Self {
            nvml: Nvml::load(),
            #[cfg(windows)]
            pdh: PdhGpuLoad::new(),
        }
    }

    pub fn temperature(&mut self) -> Option<f32> {
        self.nvml.as_ref().and_then(|n| n.temperature())
        // TODO(windows+amd): ADL2_Adapter_AdapterInfo_Get +
        // ADL2_Overdrive6_Temperature_Get via atiadlxx.dll.
    }

    pub fn load(&mut self) -> Option<f32> {
        #[cfg(windows)]
        if let Some(pdh) = self.pdh.as_mut() {
            if let Some(v) = pdh.read() {
                return Some(v);
            }
        }
        self.nvml.as_ref().and_then(|n| n.utilization())
    }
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
    device: NvmlDevice,
    get_temperature: unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn,
    get_utilization: unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn,
}

// The handle/functions are only used from the single sensor thread.
unsafe impl Send for Nvml {}

impl Nvml {
    fn load() -> Option<Self> {
        // SAFETY: loading the driver-provided NVML library; every symbol is
        // resolved and null-checked before use, and signatures follow the
        // public NVML API.
        unsafe {
            let lib = libloading::Library::new("nvml.dll").ok()?;
            let init: libloading::Symbol<unsafe extern "C" fn() -> NvmlReturn> =
                lib.get(b"nvmlInit_v2\0").ok()?;
            if init() != 0 {
                return None;
            }
            let get_handle: libloading::Symbol<
                unsafe extern "C" fn(u32, *mut NvmlDevice) -> NvmlReturn,
            > = lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
            let mut device: NvmlDevice = core::ptr::null_mut();
            if get_handle(0, &mut device) != 0 || device.is_null() {
                return None;
            }
            let get_temperature = *lib
                .get::<unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn>(
                    b"nvmlDeviceGetTemperature\0",
                )
                .ok()?;
            let get_utilization = *lib
                .get::<unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn>(
                    b"nvmlDeviceGetUtilizationRates\0",
                )
                .ok()?;
            Some(Self {
                _lib: lib,
                device,
                get_temperature,
                get_utilization,
            })
        }
    }

    fn temperature(&self) -> Option<f32> {
        let mut temp: u32 = 0;
        // Sensor type 0 = NVML_TEMPERATURE_GPU.
        let rc = unsafe { (self.get_temperature)(self.device, 0, &mut temp) };
        (rc == 0).then_some(temp as f32)
    }

    fn utilization(&self) -> Option<f32> {
        let mut util = NvmlUtilization { gpu: 0, memory: 0 };
        let rc = unsafe { (self.get_utilization)(self.device, &mut util) };
        (rc == 0).then_some((util.gpu as f32).clamp(0.0, 100.0))
    }
}

// ----------------------------------------------------------------- PDH ---

#[cfg(windows)]
struct PdhGpuLoad {
    query: windows::Win32::System::Performance::PDH_HQUERY,
    counter: windows::Win32::System::Performance::PDH_HCOUNTER,
    primed: bool,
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
        })
    }

    fn read(&mut self) -> Option<f32> {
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
            let total: f64 = items.iter().map(|i| i.FmtValue.Anonymous.doubleValue).sum();
            Some((total as f32).clamp(0.0, 100.0))
        }
    }
}
