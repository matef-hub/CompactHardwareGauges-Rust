//! CPU temperature — the one reading Windows cannot give user-mode code.
//!
//! Core/package temperature lives in model-specific registers (Intel
//! `IA32_THERM_STATUS` / `MSR_TEMPERATURE_TARGET`, AMD SMN `Tctl/Tdie`).
//! Reading MSRs requires a kernel driver; there is no supported Win32 API.
//! LibreHardwareMonitor solves this with the signed **PawnIO** driver, and
//! we do the same: the installer bundles PawnIO and installs it silently
//! (one admin prompt at install time), so the user experience stays
//! "install and it just works". If the driver is missing or the CPU is
//! unsupported, this returns `None` and the gauge shows `N/A`.
//!
//! Integration plan (needs a Windows machine to develop/test against):
//! 1. Open the PawnIO device (`\\.\PawnIO`) with `CreateFileW`.
//! 2. Load the signed PawnIO module for the vendor (IntelMSR / AMD SMN
//!    modules published by the PawnIO project, vendored into the installer
//!    with their license) via `DeviceIoControl`.
//! 3. Execute the module function that reads the thermal MSR / SMN register
//!    and convert to °C (Intel: `TjMax - digital readout`; AMD: Tctl with
//!    the known per-model offsets).
//! 4. Report the hottest core, matching the original skin.
//!
//! Until that lands and is verified on real hardware this deliberately
//! returns `None` rather than inventing a number.

pub struct CpuTemp {
    /// Whether the PawnIO device was present at startup (diagnostics /
    /// future first-run hint). Probed once; re-probed if a read fails.
    #[cfg(windows)]
    driver_present: bool,
}

impl CpuTemp {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            driver_present: probe_pawnio(),
        }
    }

    pub fn read(&mut self) -> Option<f32> {
        #[cfg(windows)]
        {
            if !self.driver_present {
                self.driver_present = probe_pawnio();
            }
            // TODO(windows): PawnIO module execution as described above.
            let _ = self.driver_present;
            None
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

/// Check the PawnIO driver device exists without keeping it open.
#[cfg(windows)]
fn probe_pawnio() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let path: Vec<u16> = "\\\\.\\PawnIO\0".encode_utf16().collect();
    // SAFETY: path is a valid NUL-terminated wide string; handle closed below.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            0, // query only, no read/write access requested
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    };
    match handle {
        Ok(h) => {
            let _ = unsafe { CloseHandle(h) };
            true
        }
        Err(_) => false,
    }
}
