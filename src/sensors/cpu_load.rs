//! Total CPU load from `GetSystemTimes` deltas — pure Win32, no driver,
//! no performance-counter setup. First sample has no delta, so it primes
//! the counters and returns `None` once.

pub struct CpuLoad {
    #[cfg(windows)]
    prev: Option<(u64, u64, u64)>, // idle, kernel, user (100 ns units)
}

impl CpuLoad {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            prev: None,
        }
    }

    #[cfg(windows)]
    pub fn read(&mut self) -> Option<f32> {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::GetSystemTimes;

        fn to_u64(ft: FILETIME) -> u64 {
            ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
        }

        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: plain out-params, all valid for the call.
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let now = (to_u64(idle), to_u64(kernel), to_u64(user));

        let prev = self.prev.replace(now)?;
        let idle_d = now.0.saturating_sub(prev.0) as f64;
        // Kernel time includes idle time.
        let total_d = (now.1.saturating_sub(prev.1) + now.2.saturating_sub(prev.2)) as f64;
        if total_d <= 0.0 {
            return None;
        }
        let load = (1.0 - idle_d / total_d) * 100.0;
        Some(load.clamp(0.0, 100.0) as f32)
    }

    #[cfg(not(windows))]
    pub fn read(&mut self) -> Option<f32> {
        None
    }
}
