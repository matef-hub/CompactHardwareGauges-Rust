//! Sensor layer.
//!
//! Everything is read directly from the OS / GPU driver — no Rainmeter, no
//! LibreHardwareMonitor web server, no plugin. The single exception is CPU
//! temperature, which on Windows requires kernel-mode MSR access; that goes
//! through the PawnIO driver bundled in the installer (see `cpu_temp`).
//!
//! Every reading is `Option`: `None` renders as `N/A`, exactly like the
//! original skins. Readings are never faked.

mod cpu_load;
mod cpu_temp;
mod gpu;

use std::sync::mpsc::Sender;
use std::time::Duration;

/// One poll of all four values. Temperatures in °C, loads in percent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub cpu_temp: Option<f32>,
    pub cpu_load: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub gpu_load: Option<f32>,
}

/// Spawn the polling thread (3 s cadence, same as the Rainmeter skins).
pub fn spawn(tx: Sender<Reading>) {
    std::thread::spawn(move || {
        let mut cpu_load = cpu_load::CpuLoad::new();
        let mut cpu_temp = cpu_temp::CpuTemp::new();
        let mut gpu = gpu::Gpu::new();
        loop {
            let reading = Reading {
                cpu_temp: cpu_temp.read(),
                cpu_load: cpu_load.read(),
                gpu_temp: gpu.temperature(),
                gpu_load: gpu.load(),
            };
            if tx.send(reading).is_err() {
                break; // UI gone
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
