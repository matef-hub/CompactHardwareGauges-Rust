//! Tiny persisted config: window position + always-on-top, stored as
//! `key=value` lines in `%APPDATA%\CompactHardwareGauges\config.txt`
//! (the Rainmeter skins saved position the same way).

use std::path::PathBuf;

#[derive(Clone, Copy)]
pub struct Config {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub always_on_top: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            always_on_top: true,
        }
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
            _ => {}
        }
    }
    cfg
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
    let _ = std::fs::write(path, text);
}
