//! `app.ron` (eframe persistence: a RON map of `key → RON string`). The `settings` entry is
//! read here before the window exists so the backend and tray start with the right values.
//! Corrupt files fall back to defaults ("Failed to decode RON").

use std::collections::HashMap;

use anycenter_catalog::{Roots, Settings};

pub fn load(roots: &Roots) -> Settings {
    let path = roots.settings_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Settings::default();
    };
    let map: HashMap<String, String> = match ron::from_str(&text) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("Failed to decode RON: {e}; using default settings");
            return Settings::default();
        }
    };
    match map.get("settings").map(|s| ron::from_str::<Settings>(s)) {
        Some(Ok(s)) => s,
        Some(Err(e)) => {
            log::warn!("couldn't read the settings ({e}); using defaults");
            Settings::default()
        }
        None => Settings::default(),
    }
}
