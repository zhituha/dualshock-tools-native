//! Persisted UI font and scale settings.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const MIN_UI_SCALE: f32 = 0.90;
pub const MAX_UI_SCALE: f32 = 1.50;
pub const DEFAULT_UI_SCALE: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiFontChoice {
    #[default]
    System,
    Inter,
}

impl UiFontChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System (Segoe UI)",
            Self::Inter => "Inter",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSettings {
    #[serde(default)]
    pub font: UiFontChoice,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            font: UiFontChoice::System,
            ui_scale: DEFAULT_UI_SCALE,
        }
    }
}

impl UiSettings {
    pub fn clamped(mut self) -> Self {
        if !self.ui_scale.is_finite() {
            self.ui_scale = DEFAULT_UI_SCALE;
        }
        self.ui_scale = self.ui_scale.clamp(MIN_UI_SCALE, MAX_UI_SCALE);
        self
    }
}

fn default_ui_scale() -> f32 {
    DEFAULT_UI_SCALE
}

pub fn settings_path() -> Result<PathBuf, String> {
    Ok(dualshock_tools::service_log::service_dir()?.join("settings.json"))
}

pub fn load() -> UiSettings {
    match settings_path().and_then(|path| load_from(&path)) {
        Ok(settings) => settings,
        Err(_) => UiSettings::default(),
    }
}

pub fn load_from(path: &Path) -> Result<UiSettings, String> {
    if !path.exists() {
        return Ok(UiSettings::default());
    }
    let text = fs::read_to_string(path).map_err(|e| format!("Cannot read settings: {e}"))?;
    let settings: UiSettings =
        serde_json::from_str(&text).map_err(|e| format!("Cannot parse settings: {e}"))?;
    Ok(settings.clamped())
}

pub fn save(settings: &UiSettings) -> Result<(), String> {
    let path = settings_path()?;
    save_to(&path, settings)
}

pub fn save_to(path: &Path, settings: &UiSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create settings folder: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&settings.clone().clamped())
        .map_err(|e| format!("Cannot encode settings: {e}"))?;
    fs::write(path, text).map_err(|e| format!("Cannot write settings: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_clamps_scale_and_keeps_font_choice() {
        let dir = std::env::temp_dir().join(format!("dst-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = UiSettings {
            font: UiFontChoice::Inter,
            ui_scale: 1.25,
        };
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.font, UiFontChoice::Inter);
        assert!((loaded.ui_scale - 1.25).abs() < f32::EPSILON);

        let too_big = UiSettings {
            font: UiFontChoice::System,
            ui_scale: 2.4,
        };
        save_to(&path, &too_big).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.ui_scale, MAX_UI_SCALE);
    }
}
