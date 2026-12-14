//! Tiny persisted config: window position, always-on-top, gauge size,
//! gap between the gauges and their order, stored as `key=value` lines
//! in `%APPDATA%\CompactHardwareGauges\config.txt` (the Rainmeter skins
//! saved position the same way). Edited via the right-click menu.

use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub always_on_top: bool,
    /// Gauge size multiplier vs. the original 116 px dial (0.6–2.5).
    pub scale: f32,
    /// Gap between the two gauges, in original-scale pixels (0–80).
    pub gap: f32,
    /// false = CPU left / GPU right (original), true = swapped.
    pub gpu_first: bool,
    /// Selected graphics adapter (DXGI description). None = auto-pick
    /// (discrete preferred over integrated).
    pub gpu_name: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            always_on_top: true,
            scale: 1.0,
            gap: 8.0,
            gpu_first: false,
            gpu_name: None,
        }
    }
}

impl Config {
    pub fn clamped(mut self) -> Self {
        if !self.scale.is_finite() {
            self.scale = 1.0;
        }
        if !self.gap.is_finite() {
            self.gap = 8.0;
        }
        self.scale = self.scale.clamp(0.6, 2.5);
        self.gap = self.gap.clamp(0.0, 80.0);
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
            ("x", v) => cfg.x = v.parse().ok(),
            ("y", v) => cfg.y = v.parse().ok(),
            ("always_on_top", v) => cfg.always_on_top = v == "1",
            ("scale", v) => {
                if let Ok(s) = v.parse() {
                    cfg.scale = s;
                }
            }
            ("gap", v) => {
                if let Ok(g) = v.parse() {
                    cfg.gap = g;
                }
            }
            ("gpu_first", v) => cfg.gpu_first = v == "1",
            ("gpu_name", v) if !v.is_empty() => cfg.gpu_name = Some(v.to_owned()),
            _ => {}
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
    if let Some(x) = cfg.x {
        text += &format!("x={x}\n");
    }
    if let Some(y) = cfg.y {
        text += &format!("y={y}\n");
    }
    text += &format!("always_on_top={}\n", cfg.always_on_top as u8);
    text += &format!("scale={}\n", cfg.scale);
    text += &format!("gap={}\n", cfg.gap);
    text += &format!("gpu_first={}\n", cfg.gpu_first as u8);
    if let Some(name) = &cfg.gpu_name {
        text += &format!("gpu_name={name}\n");
    }
    let _ = std::fs::write(path, text);
}
