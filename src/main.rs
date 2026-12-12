//! Compact Hardware Gauges — standalone Rust edition.
//!
//! One borderless, transparent, always-on-top, draggable window holding
//! the CPU and GPU gauges side by side, matching the Rainmeter original.
//! Right-click for options. Position is remembered between runs.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod gauge;
mod sensors;

use eframe::egui::{self, Rect, Vec2, ViewportBuilder, ViewportCommand, WindowLevel};
use sensors::Reading;
use std::sync::mpsc::{channel, Receiver};

struct App {
    rx: Receiver<Reading>,
    reading: Reading,
    cfg: config::Config,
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

        let response = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let cpu_rect = Rect::from_min_size(rect.min, Vec2::splat(gauge::GAUGE_SIZE));
                let gpu_rect = Rect::from_min_size(
                    rect.min + Vec2::new(gauge::GAUGE_SIZE + gauge::GAUGE_GAP, 0.0),
                    Vec2::splat(gauge::GAUGE_SIZE),
                );
                let painter = ui.painter();
                gauge::paint(
                    painter,
                    cpu_rect,
                    &gauge::CPU,
                    self.reading.cpu_temp,
                    self.reading.cpu_load,
                );
                gauge::paint(
                    painter,
                    gpu_rect,
                    &gauge::GPU,
                    self.reading.gpu_temp,
                    self.reading.gpu_load,
                );
                ui.interact(rect, ui.id().with("drag"), egui::Sense::click_and_drag())
            })
            .inner;

        // Drag anywhere on the gauges to move the window.
        if response.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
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
            if ui.button("Exit").clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        });
    }
}

fn main() -> eframe::Result {
    let cfg = config::load();
    let (tx, rx) = channel();
    sensors::spawn(tx);

    let width = gauge::GAUGE_SIZE * 2.0 + gauge::GAUGE_GAP;
    let mut viewport = ViewportBuilder::default()
        .with_title("Compact Hardware Gauges")
        .with_inner_size([width, gauge::GAUGE_SIZE])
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
            }))
        }),
    )
}
