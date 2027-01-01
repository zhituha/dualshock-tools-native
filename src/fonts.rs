//! UI font loading: embedded Inter by default, with Segoe UI as a Settings choice.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId, TextStyle};
use std::path::PathBuf;

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const CASCADIA_MONO: &[u8] = include_bytes!("../assets/fonts/CascadiaMono.ttf");

pub const HEADING_FAMILY: &str = "heading";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedFonts {
    pub ui_source: String,
    pub heading_source: String,
    pub mono_source: String,
}

pub fn install(ctx: &egui::Context, choice: crate::ui_settings::UiFontChoice) -> LoadedFonts {
    let (ui, heading) = match choice {
        crate::ui_settings::UiFontChoice::Inter => (
            FontChoice {
                bytes: INTER_REGULAR.to_vec(),
                source: "Inter Regular (embedded)".into(),
            },
            FontChoice {
                bytes: INTER_SEMIBOLD.to_vec(),
                source: "Inter SemiBold (embedded)".into(),
            },
        ),
        crate::ui_settings::UiFontChoice::System => (
            load_first(&ui_candidates(), INTER_REGULAR, "Inter Regular (embedded)"),
            load_first(
                &heading_candidates(),
                INTER_SEMIBOLD,
                "Inter SemiBold (embedded)",
            ),
        ),
    };
    let mono = load_first(
        &mono_candidates(),
        CASCADIA_MONO,
        "Cascadia Mono (embedded)",
    );

    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("ui".into(), FontData::from_owned(ui.bytes.clone()));
    fonts.font_data.insert(
        "heading".into(),
        FontData::from_owned(heading.bytes.clone()),
    );
    fonts
        .font_data
        .insert("mono".into(), FontData::from_owned(mono.bytes.clone()));

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "ui".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "mono".into());
    fonts.families.insert(
        FontFamily::Name(HEADING_FAMILY.into()),
        vec!["heading".into(), "ui".into()],
    );

    ctx.set_fonts(fonts);

    let heading_family = FontFamily::Name(HEADING_FAMILY.into());
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
                (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
                (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
                (TextStyle::Heading, FontId::new(20.0, heading_family.clone())),
                (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
            ]
            .into();
        });
    }

    let loaded = LoadedFonts {
        ui_source: ui.source,
        heading_source: heading.source,
        mono_source: mono.source,
    };
    dualshock_tools::diag::info(&format!(
        "fonts ui={} heading={} mono={}",
        loaded.ui_source, loaded.heading_source, loaded.mono_source
    ));
    loaded
}

struct FontChoice {
    bytes: Vec<u8>,
    source: String,
}

fn load_first(candidates: &[PathBuf], fallback: &[u8], fallback_name: &str) -> FontChoice {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if looks_like_sfnt(&bytes) {
                return FontChoice {
                    bytes,
                    source: path.display().to_string(),
                };
            }
        }
    }
    FontChoice {
        bytes: fallback.to_vec(),
        source: fallback_name.into(),
    }
}

fn looks_like_sfnt(bytes: &[u8]) -> bool {
    bytes.len() > 100
        && (bytes.starts_with(&[0, 1, 0, 0])
            || bytes.starts_with(b"OTTO")
            || bytes.starts_with(b"true")
            || bytes.starts_with(b"ttcf"))
}

fn windows_fonts_dir() -> PathBuf {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(windir).join("Fonts")
}

fn ui_candidates() -> Vec<PathBuf> {
    system_candidates(&[
        "SegoeUIVariable.ttf",
        "segoeuivariable.ttf",
        "segoeui.ttf",
        "SegoeUI.ttf",
    ])
}

fn heading_candidates() -> Vec<PathBuf> {
    system_candidates(&[
        "SegoeUIVariable.ttf",
        "segoeuivariable.ttf",
        "seguisb.ttf",
        "SegoeUISemibold.ttf",
        "segoeuib.ttf",
    ])
}

fn mono_candidates() -> Vec<PathBuf> {
    system_candidates(&[
        "CascadiaMono.ttf",
        "cascadiamono.ttf",
        "consola.ttf",
        "Consolas.ttf",
    ])
}

fn system_candidates(names: &[&str]) -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let dir = windows_fonts_dir();
    names.iter().map(|name| dir.join(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_fallbacks_are_truetype() {
        assert!(looks_like_sfnt(INTER_REGULAR));
        assert!(looks_like_sfnt(INTER_SEMIBOLD));
        assert!(looks_like_sfnt(CASCADIA_MONO));
    }

    #[test]
    fn missing_system_fonts_use_embedded_fallbacks() {
        let ui = load_first(&[], INTER_REGULAR, "Inter Regular (embedded)");
        assert_eq!(ui.source, "Inter Regular (embedded)");
        assert_eq!(ui.bytes, INTER_REGULAR);
    }

    #[test]
    fn windows_font_candidates_prefer_segoe_and_cascadia() {
        if cfg!(windows) {
            let ui = ui_candidates();
            assert!(ui.first().is_some_and(|p| p.ends_with("SegoeUIVariable.ttf")));
            assert!(ui.iter().any(|p| p.ends_with("segoeui.ttf")));
            let heading = heading_candidates();
            assert!(heading.iter().any(|p| p.ends_with("seguisb.ttf")));
            let mono = mono_candidates();
            assert!(mono.iter().any(|p| p.ends_with("CascadiaMono.ttf")));
            assert!(mono.iter().any(|p| p.ends_with("consola.ttf")));
        } else {
            assert!(ui_candidates().is_empty());
        }
    }
}
