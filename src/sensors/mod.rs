//! Sensor layer.
//!
//! Everything is read directly from the OS / GPU driver — no Rainmeter, no
//! LibreHardwareMonitor web server, no plugin. The single exception is CPU
//! temperature, which on Windows requires kernel-mode MSR access; that goes
//! through the PawnIO driver bundled in the installer (see `cpu_temp`).
//!
//! Every reading is `Option`: `None` renders as `N/A`, exactly like the
//! original skins. Readings are never faked. A missing temperature also
//! carries a short hint (shown under the `N/A`) and a line in the
//! diagnostic log (see `crate::diag`) saying why.

mod cpu_load;
mod cpu_temp;
mod gpu;

use std::sync::mpsc::Sender;
use std::time::Duration;

/// One poll of all four values. Temperatures in °C, loads in percent.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub cpu_temp: Option<f32>,
    pub cpu_load: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub gpu_load: Option<f32>,
    /// Why CPU temperature is unavailable, when it is.
    pub cpu_hint: Option<&'static str>,
    /// Why GPU temperature is unavailable, when it is.
    pub gpu_hint: Option<&'static str>,
    /// Name of the adapter the GPU gauge is showing.
    pub gpu_name: Option<String>,
    /// All detected adapters, for the selection menu.
    pub gpu_adapters: Vec<gpu::AdapterInfo>,
}


/// Spawn the polling thread (3 s cadence, same as the Rainmeter skins).
pub fn spawn(tx: Sender<Reading>, selected_gpu: std::sync::Arc<std::sync::Mutex<Option<String>>>) {
    std::thread::spawn(move || {
        crate::diag::log(&format!(
            "start: version {} elevated={}",
            env!("CARGO_PKG_VERSION"),
            cpu_temp::is_elevated()
        ));
        let mut cpu_load = cpu_load::CpuLoad::new();
        let mut cpu_temp = cpu_temp::CpuTemp::new();
        let mut gpu = gpu::Gpu::new(selected_gpu);
        loop {
            let (cpu_temp_value, cpu_hint) = cpu_temp.read();
            let (gpu_temp_value, gpu_hint) = gpu.temperature();
            let reading = Reading {
                cpu_temp: cpu_temp_value,
                cpu_load: cpu_load.read(),
                gpu_temp: gpu_temp_value,
                gpu_load: gpu.load(),
                cpu_hint,
                gpu_hint,
                gpu_name: gpu.selected().map(|a| a.name),
                gpu_adapters: gpu.adapters(),
            };
            if tx.send(reading).is_err() {
                break; // UI gone
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
