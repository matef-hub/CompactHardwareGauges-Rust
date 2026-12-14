//! Compact Hardware Gauges — standalone Rust edition.
//!
//! One borderless, transparent, always-on-top, draggable window holding
//! the CPU and GPU gauges side by side, matching the Rainmeter original.
//! Right-click for options: gauge size, gap between the gauges, order
//! (CPU/GPU first), always-on-top, restart as administrator (needed for
//! CPU temperature), diagnostics log. Mouse wheel over the gauges also
//! resizes. Position and settings are remembered between runs.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod diag;
mod gauge;
mod sensors;

use eframe::egui::{self, Rect, Vec2, ViewportBuilder, ViewportCommand, WindowLevel};
use sensors::Reading;
use std::sync::mpsc::{channel, Receiver};

struct App {
    rx: Receiver<Reading>,
    reading: Reading,
    cfg: config::Config,
    selected_gpu: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Last window size sent to the viewport, to avoid command spam.
    sent_size: Vec2,
}

impl App {
    fn window_size(&self) -> Vec2 {
        let dial = gauge::GAUGE_SIZE * self.cfg.scale;
        Vec2::new(dial * 2.0 + self.cfg.gap * self.cfg.scale, dial)
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0] // transparent; only the dials are painted
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(r) = self.rx.try_recv() {
            self.reading = r;
        }
        // Sensor thread polls every 3 s; wake up to repaint then.
        ctx.request_repaint_after(std::time::Duration::from_secs(3));

        // Keep the window sized to the current scale/gap settings.
        let size = self.window_size();
        if (size - self.sent_size).length() > 0.5 {
            self.sent_size = size;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }

        let dial = gauge::GAUGE_SIZE * self.cfg.scale;
        let gap = self.cfg.gap * self.cfg.scale;
        let reading = self.reading.clone();
        let gpu_first = self.cfg.gpu_first;

        let response = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let first = Rect::from_min_size(rect.min, Vec2::splat(dial));
                let second =
                    Rect::from_min_size(rect.min + Vec2::new(dial + gap, 0.0), Vec2::splat(dial));
                let painter = ui.painter();
                let (cpu_rect, gpu_rect) = if gpu_first {
                    (second, first)
                } else {
                    (first, second)
                };
                gauge::paint(
                    painter,
                    cpu_rect,
                    &gauge::CPU,
                    reading.cpu_temp,
                    reading.cpu_load,
                    reading.cpu_hint,
                );
                gauge::paint(
                    painter,
                    gpu_rect,
                    &gauge::GPU,
                    reading.gpu_temp,
                    reading.gpu_load,
                    reading.gpu_hint,
                );
                ui.interact(rect, ui.id().with("drag"), egui::Sense::click_and_drag())
            })
            .inner;

        // Drag anywhere on the gauges to move the window.
        if response.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        // Mouse wheel over the gauges resizes them.
        if response.hovered() {
            let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let factor = if scroll > 0.0 { 1.05 } else { 1.0 / 1.05 };
                self.cfg.scale = (self.cfg.scale * factor).clamp(0.6, 2.5);
                config::save(&self.cfg);
            }
        }

        // Remember position whenever it settles somewhere new.
        if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
            if self.cfg.x != Some(outer.min.x) || self.cfg.y != Some(outer.min.y) {
                self.cfg.x = Some(outer.min.x);
                self.cfg.y = Some(outer.min.y);
                config::save(&self.cfg);
            }
        }

        response.context_menu(|ui| {
            ui.set_min_width(220.0);
            ui.label("Gauge size");
            let mut scale = self.cfg.scale;
            if ui
                .add(egui::Slider::new(&mut scale, 0.6..=2.5).show_value(false))
                .changed()
            {
                self.cfg.scale = scale;
                config::save(&self.cfg);
            }
            ui.horizontal(|ui| {
                for (label, value) in [("Small", 0.8), ("Normal", 1.0), ("Large", 1.3), ("XL", 1.6)]
                {
                    if ui.button(label).clicked() {
                        self.cfg.scale = value;
                        config::save(&self.cfg);
                    }
                }
            });
            ui.separator();
            ui.label("Gap between gauges");
            let mut gap = self.cfg.gap;
            if ui
                .add(egui::Slider::new(&mut gap, 0.0..=80.0).show_value(false))
                .changed()
            {
                self.cfg.gap = gap;
                config::save(&self.cfg);
            }
            let mut gpu_first = self.cfg.gpu_first;
            if ui
                .checkbox(&mut gpu_first, "GPU first (swap order)")
                .changed()
            {
                self.cfg.gpu_first = gpu_first;
                config::save(&self.cfg);
            }
            ui.separator();
            if let Some(name) = &self.reading.gpu_name {
                ui.label(format!("GPU: {name}"));
            }
            if self.reading.gpu_adapters.len() > 1 {
                ui.menu_button("Graphics card", |ui| {
                    let current = self.cfg.gpu_name.clone();
                    if ui
                        .radio(current.is_none(), "Auto (discrete first)")
                        .clicked()
                    {
                        self.cfg.gpu_name = None;
                        *self.selected_gpu.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        config::save(&self.cfg);
                        ui.close();
                    }
                    for adapter in self.reading.gpu_adapters.clone() {
                        let label = if adapter.integrated {
                            format!("{} (integrated)", adapter.name)
                        } else {
                            adapter.name.clone()
                        };
                        if ui
                            .radio(current.as_deref() == Some(adapter.name.as_str()), label)
                            .clicked()
                        {
                            self.cfg.gpu_name = Some(adapter.name.clone());
                            *self.selected_gpu.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(adapter.name.clone());
                            config::save(&self.cfg);
                            ui.close();
                        }
                    }
                });
            }
            let mut on_top = self.cfg.always_on_top;
            if ui.checkbox(&mut on_top, "Always on top").changed() {
                self.cfg.always_on_top = on_top;
                config::save(&self.cfg);
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                }));
            }
            ui.separator();
            #[cfg(windows)]
            if ui.button("Restart as administrator").clicked() {
                restart_elevated();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            if ui.button("Open diagnostics log").clicked() {
                if let Some(path) = diag::log_path() {
                    let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
                }
                ui.close();
            }
            if ui.button("Exit").clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        });
    }
}

/// Relaunch this exe elevated (UAC prompt). CPU temperature needs admin
/// rights for the PawnIO device; the installer's logon task normally
/// handles this, but a manually launched copy can fix itself here.
#[cfg(windows)]
fn restart_elevated() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = exe.to_string_lossy().encode_utf16().chain([0]).collect();
    // SAFETY: standard ShellExecuteW "runas" relaunch with valid strings.
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn main() -> eframe::Result {
    let cfg = config::load();
    let selected_gpu = std::sync::Arc::new(std::sync::Mutex::new(cfg.gpu_name.clone()));
    let (tx, rx) = channel();
    sensors::spawn(tx, selected_gpu.clone());

    let dial = gauge::GAUGE_SIZE * cfg.scale;
    let width = dial * 2.0 + cfg.gap * cfg.scale;
    let mut viewport = ViewportBuilder::default()
        .with_title("Compact Hardware Gauges")
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.rgba")).to_vec(),
            width: 64,
            height: 64,
        }))
        .with_inner_size([width, dial])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_window_level(if cfg.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    if let (Some(x), Some(y)) = (cfg.x, cfg.y) {
        viewport = viewport.with_position([x, y]);
    }

    eframe::run_native(
        "Compact Hardware Gauges",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |_cc| {
            Ok(Box::new(App {
                rx,
                reading: Reading::default(),
                cfg,
                selected_gpu,
                sent_size: Vec2::new(width, dial),
            }))
        }),
    )
}
