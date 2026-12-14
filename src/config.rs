//! Tiny persisted config: per-gauge window position and size,
//! always-on-top, selected GPU, stored as `key=value` lines in
//! `%APPDATA%\CompactHardwareGauges\config.txt`. Edited via the
//! right-click menu. Legacy single-window keys (`x`, `y`, `scale`,
//! `gap`, `gpu_first`) are still read so an upgrade keeps the CPU
//! gauge where the combined window was; the GPU gauge starts beside
//! it and is independent from then on.

use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub cpu_x: Option<f32>,
    pub cpu_y: Option<f32>,
    pub gpu_x: Option<f32>,
    pub gpu_y: Option<f32>,
    pub always_on_top: bool,
    /// Per-gauge size multiplier vs. the original 116 px dial (0.6–2.5).
    pub cpu_scale: f32,
    pub gpu_scale: f32,
    /// Selected graphics adapter (DXGI description). None = auto-pick
    /// (discrete preferred over integrated).
    pub gpu_name: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cpu_x: None,
            cpu_y: None,
            gpu_x: None,
            gpu_y: None,
            always_on_top: true,
            cpu_scale: 1.0,
            gpu_scale: 1.0,
            gpu_name: None,
        }
    }
}

impl Config {
    pub fn clamped(mut self) -> Self {
        for scale in [&mut self.cpu_scale, &mut self.gpu_scale] {
            if !scale.is_finite() {
                *scale = 1.0;
            }
            *scale = scale.clamp(0.6, 2.5);
        }
        self
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("CompactHardwareGauges").join("config.txt"))
}

pub fn load() -> Config {
    let mut cfg = Config::default();
    // Legacy single-window values, used only when the per-gauge keys
    // are absent (first run after upgrading).
    let (mut legacy_x, mut legacy_y, mut legacy_scale) = (None, None, None);
    let Some(path) = config_path() else {
        return cfg;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return cfg;
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match (k.trim(), v.trim()) {
            ("cpu_x", v) => cfg.cpu_x = v.parse().ok(),
            ("cpu_y", v) => cfg.cpu_y = v.parse().ok(),
            ("gpu_x", v) => cfg.gpu_x = v.parse().ok(),
            ("gpu_y", v) => cfg.gpu_y = v.parse().ok(),
            ("x", v) => legacy_x = v.parse().ok(),
            ("y", v) => legacy_y = v.parse().ok(),
            ("always_on_top", v) => cfg.always_on_top = v == "1",
            ("cpu_scale", v) => {
                if let Ok(s) = v.parse() {
                    cfg.cpu_scale = s;
                }
            }
            ("gpu_scale", v) => {
                if let Ok(s) = v.parse() {
                    cfg.gpu_scale = s;
                }
            }
            ("scale", v) => legacy_scale = v.parse().ok(),
            ("gpu_name", v) if !v.is_empty() => cfg.gpu_name = Some(v.to_owned()),
            _ => {}
        }
    }
    if cfg.cpu_x.is_none() {
        cfg.cpu_x = legacy_x;
    }
    if cfg.cpu_y.is_none() {
        cfg.cpu_y = legacy_y;
    }
    if let Some(scale) = legacy_scale {
        // Only inherit the legacy size when no per-gauge size was saved;
        // cpu_scale/gpu_scale default to 1.0, so check the raw text.
        if !text.contains("cpu_scale=") {
            cfg.cpu_scale = scale;
        }
        if !text.contains("gpu_scale=") {
            cfg.gpu_scale = scale;
        }
    }
    cfg.clamped()
}

pub fn save(cfg: &Config) {
    let Some(path) = config_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut text = String::new();
    if let Some(x) = cfg.cpu_x {
        text += &format!("cpu_x={x}\n");
    }
    if let Some(y) = cfg.cpu_y {
        text += &format!("cpu_y={y}\n");
    }
    if let Some(x) = cfg.gpu_x {
        text += &format!("gpu_x={x}\n");
    }
    if let Some(y) = cfg.gpu_y {
        text += &format!("gpu_y={y}\n");
    }
    text += &format!("always_on_top={}\n", cfg.always_on_top as u8);
    text += &format!("cpu_scale={}\n", cfg.cpu_scale);
    text += &format!("gpu_scale={}\n", cfg.gpu_scale);
    if let Some(name) = &cfg.gpu_name {
        text += &format!("gpu_name={name}\n");
    }
    let _ = std::fs::write(path, text);
}
