//! CPU temperature — the one reading Windows cannot give user-mode code.
//!
//! Core/package temperature lives in model-specific registers (Intel
//! `IA32_THERM_STATUS` / `MSR_TEMPERATURE_TARGET`, AMD SMN `Tctl`).
//! Reading MSRs requires a kernel driver; there is no supported Win32 API.
//! LibreHardwareMonitor solves this with the signed **PawnIO** driver, and
//! we do the same: the installer bundles PawnIO and installs it silently
//! (one admin prompt at install time), so the user experience stays
//! "install and it just works".
//!
//! How it works here:
//! 1. Detect the CPU vendor via CPUID (`GenuineIntel` / `AuthenticAMD`)
//!    and pick the matching signed PawnIO module (`IntelMSR.bin` /
//!    `AMDFamily17.bin`, shipped by the installer into `pawnio\` next to
//!    the exe).
//! 2. Open the PawnIO device (`\\?\GLOBALROOT\Device\PawnIO`) and load
//!    the module into that handle (one module per handle). The device is
//!    accessible to SYSTEM/administrators only, so the installer starts
//!    the app at logon via an elevated scheduled task; a manually
//!    launched non-admin instance simply gets `None` here and the gauge
//!    shows `N/A` — never a faked number.
//! 3. Execute the module's `ioctl_read_msr` / `ioctl_read_smn` function
//!    and convert to °C (Intel: `TjMax - digital readout`; AMD: SMN
//!    `Tctl` field with the range-select offset).
//!
//! Any failure (driver missing, not elevated, module file absent,
//! unsupported CPU, implausible value) yields `None`. A failed open/load
//! is retried with backoff, so installing the driver or relaunching
//! elevated recovers without restarting the app.
//!
//! Status: implemented from the documented PawnIO IOCTL protocol (as
//! used by LibreHardwareMonitor and other open-source clients) but not
//! yet verified on real Windows hardware — first real test is on the
//! target machine after a CI build.

pub struct CpuTemp {
    #[cfg(windows)]
    inner: win::PawnIo,
}

impl CpuTemp {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            inner: win::PawnIo::new(),
        }
    }

    /// Temperature plus, when unavailable, the short reason shown under
    /// the gauge's `N/A` (full detail goes to the diagnostic log).
    pub fn read(&mut self) -> (Option<f32>, Option<&'static str>) {
        #[cfg(windows)]
        {
            self.inner.read()
        }
        #[cfg(not(windows))]
        {
            (None, Some("Windows only"))
        }
    }
}

/// Whether this process runs with an elevated (administrator) token.
/// The PawnIO device is admin-only, so this decides CPU temperature.
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        win::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, StartServiceW, SC_MANAGER_CONNECT,
        SERVICE_START,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// PawnIO device path. The driver restricts access to
    /// SYSTEM/administrators; a non-elevated open fails with
    /// access-denied and we report `N/A`.
    const DEVICE_PATH: &str = r"\\?\GLOBALROOT\Device\PawnIO";

    // PawnIO IOCTLs: CTL_CODE(41394, function, METHOD_BUFFERED,
    // FILE_ANY_ACCESS) = (41394 << 16) | (function << 2).
    /// Load a signed module (.bin bytes) into this handle.
    const IOCTL_LOAD_MODULE: u32 = (41394 << 16) | (0x821 << 2);
    /// Execute a module function: input is a 32-byte NUL-padded ASCII
    /// function name followed by little-endian u64 arguments; output is
    /// little-endian u64 results.
    const IOCTL_EXECUTE: u32 = (41394 << 16) | (0x841 << 2);

    // Intel MSRs (present since Nehalem, so fine on e.g. Xeon W3680).
    const MSR_TEMPERATURE_TARGET: u64 = 0x1A2; // TjMax in bits 23:16
    const MSR_PACKAGE_THERM_STATUS: u64 = 0x1B1; // readout 22:16, valid bit 31
    const MSR_THERM_STATUS: u64 = 0x19C; // per-core fallback, same layout

    /// AMD SMN `THM_TCON_CUR_TMP` (Tctl), family 17h and later.
    const SMN_TCTL: u64 = 0x0005_9800;

    /// Tctl sanity ceiling. The SMN field spans 0–255.9 °C and AMD exposes
    /// no TjMax register through SMN, so anything above this is a misread
    /// rather than a real temperature. Intel does not use this: its bound
    /// is the CPU's own TjMax (see `therm_status_celsius`).
    const TCTL_MAX: f32 = 120.0;

    const RETRY_MIN: Duration = Duration::from_secs(5);
    const RETRY_MAX: Duration = Duration::from_secs(300);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Vendor {
        Intel,
        Amd,
        Unknown,
    }

    impl Vendor {
        fn detect() -> Self {
            // CPUID leaf 0: vendor string in EBX, EDX, ECX (in that order).
            let r = std::arch::x86_64::__cpuid(0);
            let mut name = [0u8; 12];
            name[0..4].copy_from_slice(&r.ebx.to_le_bytes());
            name[4..8].copy_from_slice(&r.edx.to_le_bytes());
            name[8..12].copy_from_slice(&r.ecx.to_le_bytes());
            match &name {
                b"GenuineIntel" => Vendor::Intel,
                b"AuthenticAMD" => Vendor::Amd,
                _ => Vendor::Unknown,
            }
        }

        fn module_file(self) -> Option<&'static str> {
            match self {
                Vendor::Intel => Some("IntelMSR.bin"),
                Vendor::Amd => Some("AMDFamily17.bin"),
                Vendor::Unknown => None,
            }
        }
    }

    /// Temperature from an IA32_THERM_STATUS-style MSR: bit 31 says the
    /// reading is valid, bits 22:16 count degrees below TjMax. A value is
    /// only accepted inside the sensor's own range (above 0 °C, at or below
    /// TjMax) instead of a fixed 120 °C ceiling that says nothing about the
    /// part being read.
    fn therm_status_celsius(raw: u64, tjmax: f32) -> Option<f32> {
        if raw & (1 << 31) == 0 {
            return None;
        }
        let temp = tjmax - ((raw >> 16) & 0x7F) as f32;
        (temp > 0.0 && temp <= tjmax).then_some(temp)
    }

    /// Logical processors to scan, capped at one affinity group (64).
    fn core_count() -> usize {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(64)
    }

    /// Pins the calling thread to one core for the life of the guard and
    /// restores the previous affinity mask on drop: a per-core MSR can only
    /// be read from the core it belongs to.
    struct ThreadPin {
        previous: usize,
    }

    impl ThreadPin {
        fn to_core(core: usize) -> Option<Self> {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
            // SAFETY: the pseudo-handle for the calling thread and a mask
            // with a single bit set; the previous mask is restored in drop.
            unsafe {
                let previous = SetThreadAffinityMask(GetCurrentThread(), 1usize << core);
                (previous != 0).then_some(Self { previous })
            }
        }
    }

    impl Drop for ThreadPin {
        fn drop(&mut self) {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
            // SAFETY: restoring the mask this thread had before pinning.
            unsafe {
                SetThreadAffinityMask(GetCurrentThread(), self.previous);
            }
        }
    }

    pub struct PawnIo {
        vendor: Vendor,
        /// Open device handle with the vendor module loaded, stored as a
        /// raw value so the struct stays `Send` for the polling thread.
        handle: Option<isize>,
        /// Cached Intel TjMax (°C); read once per successful connection.
        tjmax: Option<f32>,
        next_retry: Instant,
        backoff: Duration,
        /// Short reason for the current unavailability (gauge hint).
        hint: Option<&'static str>,
    }

    impl PawnIo {
        pub fn new() -> Self {
            Self {
                vendor: Vendor::detect(),
                handle: None,
                tjmax: None,
                next_retry: Instant::now(),
                backoff: RETRY_MIN,
                hint: None,
            }
        }

        pub fn read(&mut self) -> (Option<f32>, Option<&'static str>) {
            if self.handle.is_none() {
                if Instant::now() < self.next_retry {
                    return (None, self.hint);
                }
                match self.open_and_load() {
                    Ok(handle) => {
                        self.handle = Some(handle);
                        self.tjmax = None;
                        self.backoff = RETRY_MIN;
                        self.hint = None;
                        crate::diag::log("cpu: PawnIO device open, module loaded");
                    }
                    Err(hint) => {
                        self.hint = Some(hint);
                        self.schedule_retry();
                        return (None, self.hint);
                    }
                }
            }
            match self.read_temperature() {
                Ok(Some(temp)) => (Some(temp), None),
                Ok(None) => (None, Some("no valid CPU reading")),
                Err(()) => {
                    // Transport-level failure (driver stopped, handle
                    // invalidated, ...): drop the handle and reconnect
                    // after a backoff instead of hammering every poll.
                    crate::diag::log("cpu: PawnIO execute failed, reconnecting");
                    self.close();
                    self.hint = Some("driver read failed");
                    self.schedule_retry();
                    (None, self.hint)
                }
            }
        }

        fn schedule_retry(&mut self) {
            self.next_retry = Instant::now() + self.backoff;
            self.backoff = (self.backoff * 2).min(RETRY_MAX);
        }

        fn close(&mut self) {
            if let Some(raw) = self.handle.take() {
                // SAFETY: raw came from a successful CreateFileW and is
                // closed exactly once (take() clears it first).
                let _ = unsafe { CloseHandle(HANDLE(raw as *mut c_void)) };
            }
            self.tjmax = None;
        }

        /// Open the device and load the vendor module into the handle.
        /// On failure returns the short hint for the gauge; the precise
        /// error (Win32 code, paths tried) goes to the diagnostic log —
        /// the first Windows test failed silently here, which is exactly
        /// what this logging exists to prevent next time.
        fn open_and_load(&self) -> Result<isize, &'static str> {
            let Some(module_name) = self.vendor.module_file() else {
                crate::diag::log("cpu: unknown CPU vendor, no PawnIO module");
                return Err("unsupported CPU");
            };
            let Some(module_path) = find_module(module_name) else {
                crate::diag::log(&format!(
                    "cpu: module {module_name} not found next to exe or in pawnio\\ subfolder"
                ));
                return Err("sensor module missing");
            };
            let module = std::fs::read(&module_path).map_err(|e| {
                crate::diag::log(&format!("cpu: cannot read {}: {e}", module_path.display()));
                "sensor module unreadable"
            })?;
            if module.is_empty() {
                return Err("sensor module empty");
            }
            let handle = match open_device() {
                Ok(h) => h,
                Err(first) => {
                    // The driver service may be installed but not started
                    // (demand-start). Best-effort start, then retry once.
                    start_pawnio_service();
                    open_device().map_err(|e| {
                        let code = e.code().0;
                        crate::diag::log(&format!(
                            "cpu: open PawnIO device failed win32={code} (first={}) elevated={}",
                            first.code().0,
                            is_elevated()
                        ));
                        // 5 = ERROR_ACCESS_DENIED: device is admin-only.
                        // 2/3 = not found: driver not installed.
                        match code {
                            5 => "run as administrator",
                            2 | 3 => "driver not installed",
                            _ => "driver unavailable",
                        }
                    })?
                }
            };
            // SAFETY: handle is a live device handle; module bytes are a
            // valid input buffer for the duration of the call.
            let loaded = unsafe {
                DeviceIoControl(
                    handle,
                    IOCTL_LOAD_MODULE,
                    Some(module.as_ptr() as *const c_void),
                    module.len() as u32,
                    None,
                    0,
                    None,
                    None,
                )
            };
            if let Err(e) = loaded {
                crate::diag::log(&format!(
                    "cpu: PawnIO load module {} failed win32={}",
                    module_path.display(),
                    e.code().0
                ));
                // SAFETY: closing the handle we just opened.
                let _ = unsafe { CloseHandle(handle) };
                return Err("driver module rejected");
            }
            Ok(handle.0 as isize)
        }

        /// Execute a module function with u64 arguments, returning the
        /// first u64 result. `Err(())` = the IOCTL itself failed.
        fn execute(&self, function: &str, args: &[u64]) -> Result<u64, ()> {
            let raw = self.handle.ok_or(())?;
            let mut input = vec![0u8; 32 + 8 * args.len()];
            let name = function.as_bytes();
            input[..name.len().min(31)].copy_from_slice(&name[..name.len().min(31)]);
            for (i, arg) in args.iter().enumerate() {
                input[32 + 8 * i..40 + 8 * i].copy_from_slice(&arg.to_le_bytes());
            }
            let mut output = [0u8; 8];
            let mut returned: u32 = 0;
            // SAFETY: handle is our loaded PawnIO handle; input/output
            // buffers are valid for the duration of the call.
            unsafe {
                DeviceIoControl(
                    HANDLE(raw as *mut c_void),
                    IOCTL_EXECUTE,
                    Some(input.as_ptr() as *const c_void),
                    input.len() as u32,
                    Some(output.as_mut_ptr() as *mut c_void),
                    output.len() as u32,
                    Some(&mut returned),
                    None,
                )
            }
            .map_err(|_| ())?;
            if returned < 8 {
                return Err(());
            }
            Ok(u64::from_le_bytes(output))
        }

        fn read_temperature(&mut self) -> Result<Option<f32>, ()> {
            match self.vendor {
                Vendor::Intel => self.intel_temperature(),
                Vendor::Amd => self.amd_temperature(),
                Vendor::Unknown => Ok(None),
            }
        }

        fn intel_temperature(&mut self) -> Result<Option<f32>, ()> {
            let tjmax = match self.tjmax {
                Some(t) => t,
                None => {
                    let raw = self.execute("ioctl_read_msr", &[MSR_TEMPERATURE_TARGET])?;
                    let reported = ((raw >> 16) & 0xFF) as f32;
                    // Some CPUs report 0 or nonsense here; 100 °C is the
                    // standard fallback (and correct for Westmere Xeons
                    // such as the W3680 if the field were ever empty).
                    let t = if (60.0..=120.0).contains(&reported) {
                        reported
                    } else {
                        100.0
                    };
                    self.tjmax = Some(t);
                    t
                }
            };
            // The hottest reading wins. The package MSR (0x1B1) reports
            // the package-wide value; every core's own IA32_THERM_STATUS
            // (0x19C) has to be read with the polling thread pinned to
            // that core. The old code fell back to whichever core the
            // thread happened to run on, which is not the hottest one.
            let mut hottest: Option<f32> = None;
            if let Ok(raw) = self.execute("ioctl_read_msr", &[MSR_PACKAGE_THERM_STATUS]) {
                hottest = therm_status_celsius(raw, tjmax);
            }
            for core in 0..core_count() {
                let Some(_pin) = ThreadPin::to_core(core) else {
                    continue;
                };
                let Ok(raw) = self.execute("ioctl_read_msr", &[MSR_THERM_STATUS]) else {
                    continue;
                };
                if let Some(t) = therm_status_celsius(raw, tjmax) {
                    hottest = Some(match hottest {
                        Some(h) if h >= t => h,
                        _ => t,
                    });
                }
            }
            Ok(hottest)
        }

        fn amd_temperature(&mut self) -> Result<Option<f32>, ()> {
            // SMN reads return a 32-bit register in the low bits.
            let raw = self.execute("ioctl_read_smn", &[SMN_TCTL])? as u32;
            // THM_TCON_CUR_TMP: bits 31:21 = temperature in 0.125 °C
            // steps; bit 19 (CUR_TEMP_RANGE_SEL) set means the range is
            // shifted by -49 °C. This is the conversion used by the
            // Linux k10temp driver and LibreHardwareMonitor.
            let mut temp = ((raw >> 21) & 0x7FF) as f32 * 0.125;
            if raw & (1 << 19) != 0 {
                temp -= 49.0;
            }
            // Note: this is Tctl. A few early Ryzen X/Threadripper models
            // add a +10/+20 °C reporting offset on top of the die
            // temperature; we deliberately report Tctl as-is rather than
            // guessing a per-model table we cannot verify here.
            if temp > 0.0 && temp <= TCTL_MAX {
                Ok(Some(temp))
            } else {
                Ok(None)
            }
        }
    }

    impl Drop for PawnIo {
        fn drop(&mut self) {
            self.close();
        }
    }

    fn open_device() -> windows::core::Result<HANDLE> {
        let path: Vec<u16> = DEVICE_PATH.encode_utf16().chain([0]).collect();
        // SAFETY: path is a valid NUL-terminated wide string.
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
    }

    /// Elevated-token check via TokenElevation (no shell32 dependency).
    pub fn is_elevated() -> bool {
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: standard token query; handle closed before return.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut returned: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut returned,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }

    /// Best-effort start of the PawnIO driver service; all errors ignored
    /// (not installed, already running, or not elevated).
    fn start_pawnio_service() {
        let name: Vec<u16> = "PawnIO\0".encode_utf16().collect();
        // SAFETY: standard SCM calls with valid NUL-terminated strings;
        // every opened handle is closed below.
        unsafe {
            let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
                return;
            };
            if let Ok(service) = OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_START) {
                let _ = StartServiceW(service, None);
                let _ = CloseServiceHandle(service);
            }
            let _ = CloseServiceHandle(scm);
        }
    }

    /// Locate a signed module file: `pawnio\` next to the exe first (the
    /// installer's layout), then the exe directory and the working
    /// directory (developer runs from a build tree).
    fn find_module(file_name: &str) -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("pawnio").join(file_name));
                candidates.push(dir.join(file_name));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("pawnio").join(file_name));
            candidates.push(cwd.join(file_name));
        }
        candidates.into_iter().find(|p| p.is_file())
    }
}
