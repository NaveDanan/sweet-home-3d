//! Windows font-profile integration for the source-compatible desktop view.
//!
//! Sweet Home 3D's Java UI obtains its component font from the Windows look
//! and feel.  On the fixed Windows profile used by the plan oracle this is
//! Tahoma 11.  Tahoma is proprietary, so this module only discovers a local
//! Windows installation and never embeds or copies its bytes.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_LOCAL_FONT_BYTES: u64 = 16 * 1024 * 1024;
const TAHOMA_REGULAR_DATA: &str = "sh3d_windows_tahoma_regular_data";
const TAHOMA_BOLD_DATA: &str = "sh3d_windows_tahoma_bold_data";
const TAHOMA_REGULAR_FAMILY: &str = "sh3d_windows_tahoma_regular";
const TAHOMA_BOLD_FAMILY: &str = "sh3d_windows_tahoma_bold";
const TAHOMA_ITALIC_FAMILY: &str = "sh3d_windows_tahoma_italic";
const TAHOMA_BOLD_ITALIC_FAMILY: &str = "sh3d_windows_tahoma_bold_italic";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFontStatus {
    Loaded,
    Missing,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowsTahomaProfile {
    pub regular: LocalFontStatus,
    pub bold: LocalFontStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WindowsTahomaPaths {
    regular: PathBuf,
    bold: PathBuf,
}

impl WindowsTahomaPaths {
    fn under(windows_directory: &Path) -> Self {
        let fonts = windows_directory.join("Fonts");
        Self {
            regular: fonts.join("tahoma.ttf"),
            bold: fonts.join("tahomabd.ttf"),
        }
    }

    fn local_system() -> Self {
        let windows_directory = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        Self::under(&windows_directory)
    }
}

#[derive(Debug)]
struct LocalFont {
    status: LocalFontStatus,
    bytes: Option<Vec<u8>>,
}

fn read_bounded_font(path: &Path) -> LocalFont {
    let Ok(metadata) = fs::metadata(path) else {
        return LocalFont {
            status: LocalFontStatus::Missing,
            bytes: None,
        };
    };
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_LOCAL_FONT_BYTES {
        return LocalFont {
            status: LocalFontStatus::Rejected,
            bytes: None,
        };
    }
    match fs::read(path) {
        Ok(bytes) if is_sfnt_font(&bytes) => LocalFont {
            status: LocalFontStatus::Loaded,
            bytes: Some(bytes),
        },
        _ => LocalFont {
            status: LocalFontStatus::Rejected,
            bytes: None,
        },
    }
}

fn is_sfnt_font(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0, 1, 0, 0])
        || bytes.starts_with(b"OTTO")
        || bytes.starts_with(b"true")
        || bytes.starts_with(b"ttcf")
}

fn named_family(name: &'static str) -> FontFamily {
    FontFamily::Name(name.into())
}

fn install_family(
    definitions: &mut FontDefinitions,
    family_name: &'static str,
    primary_font: Option<&str>,
    proportional_fallbacks: &[String],
) {
    let mut fonts =
        Vec::with_capacity(proportional_fallbacks.len() + usize::from(primary_font.is_some()));
    if let Some(primary_font) = primary_font {
        fonts.push(primary_font.to_owned());
    }
    fonts.extend_from_slice(proportional_fallbacks);
    definitions
        .families
        .insert(named_family(family_name), fonts);
}

fn configure_definitions(
    definitions: &mut FontDefinitions,
    regular: Option<Vec<u8>>,
    bold: Option<Vec<u8>>,
) {
    let proportional_fallbacks = definitions
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(regular) = regular {
        definitions.font_data.insert(
            TAHOMA_REGULAR_DATA.to_owned(),
            Arc::new(FontData::from_owned(regular)),
        );
        definitions
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, TAHOMA_REGULAR_DATA.to_owned());
    }
    if let Some(bold) = bold {
        definitions.font_data.insert(
            TAHOMA_BOLD_DATA.to_owned(),
            Arc::new(FontData::from_owned(bold)),
        );
    }

    let regular_font = definitions
        .font_data
        .contains_key(TAHOMA_REGULAR_DATA)
        .then_some(TAHOMA_REGULAR_DATA);
    let bold_font = definitions
        .font_data
        .contains_key(TAHOMA_BOLD_DATA)
        .then_some(TAHOMA_BOLD_DATA)
        .or(regular_font);
    install_family(
        definitions,
        TAHOMA_REGULAR_FAMILY,
        regular_font,
        &proportional_fallbacks,
    );
    install_family(
        definitions,
        TAHOMA_BOLD_FAMILY,
        bold_font,
        &proportional_fallbacks,
    );
    // epaint 0.36 FontId has no slant or weight fields. Tahoma installations
    // normally contain regular and bold only, so italic requests retain a
    // distinct semantic family but resolve to the corresponding upright face.
    install_family(
        definitions,
        TAHOMA_ITALIC_FAMILY,
        regular_font,
        &proportional_fallbacks,
    );
    install_family(
        definitions,
        TAHOMA_BOLD_ITALIC_FAMILY,
        bold_font,
        &proportional_fallbacks,
    );
}

fn install_from_paths(ctx: &egui::Context, paths: &WindowsTahomaPaths) -> WindowsTahomaProfile {
    let regular = read_bounded_font(&paths.regular);
    let bold = read_bounded_font(&paths.bold);
    let profile = WindowsTahomaProfile {
        regular: regular.status,
        bold: bold.status,
    };
    let mut definitions = FontDefinitions::default();
    configure_definitions(&mut definitions, regular.bytes, bold.bytes);
    sh3d_app::system_fonts::installed().configure_families(&mut definitions);
    ctx.set_fonts(definitions);
    profile
}

/// Installs locally available Tahoma faces and keeps egui's built-in fonts as
/// an ordered fallback for missing files and glyph coverage.
pub(crate) fn install_windows_tahoma(ctx: &egui::Context) -> WindowsTahomaProfile {
    let _ = sh3d_app::system_fonts::installed();
    install_from_paths(ctx, &WindowsTahomaPaths::local_system())
}

fn is_java_logical_monospace(font_name: Option<&str>) -> bool {
    font_name.is_some_and(|name| {
        name.eq_ignore_ascii_case("monospaced")
            || name.eq_ignore_ascii_case("monospace")
            || name.eq_ignore_ascii_case("dialoginput")
    })
}

/// Resolves Java `TextStyle` family/style fields to the closest epaint face.
/// Unknown physical Java font names follow Java's logical-dialog fallback and
/// therefore resolve through the canonical proportional Windows UI profile.
pub(crate) fn plan_font_id(
    size_points: f32,
    font_name: Option<&str>,
    bold: bool,
    italic: bool,
) -> FontId {
    if let Some(name) = font_name
        && !name.eq_ignore_ascii_case("Tahoma")
        && let Some(family) = sh3d_app::system_fonts::installed().family(name, bold, italic)
    {
        return FontId::new(size_points, family);
    }
    if is_java_logical_monospace(font_name) {
        return FontId::monospace(size_points);
    }
    let family = match (bold, italic) {
        (false, false) => TAHOMA_REGULAR_FAMILY,
        (true, false) => TAHOMA_BOLD_FAMILY,
        (false, true) => TAHOMA_ITALIC_FAMILY,
        (true, true) => TAHOMA_BOLD_ITALIC_FAMILY,
    };
    FontId::new(size_points, named_family(family))
}

pub(crate) fn plan_text_layout_job(
    value: String,
    font_id: FontId,
    color: egui::Color32,
    italic: bool,
) -> egui::text::LayoutJob {
    let synthetic_italic =
        italic && !sh3d_app::system_fonts::installed().is_italic_face(&font_id.family);
    let mut job = egui::text::LayoutJob::simple(value, font_id, color, f32::INFINITY);
    if let Some(section) = job.sections.first_mut() {
        section.format.italics = synthetic_italic;
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    #[cfg(windows)]
    fn installed_physical_font_does_not_render_as_tahoma() {
        assert!(Path::new(r"C:\Windows\Fonts\times.ttf").exists());
        assert_ne!(
            plan_font_id(24.0, Some("Times New Roman"), false, false).family,
            plan_font_id(24.0, Some("Tahoma"), false, false).family,
            "selecting a PC font must select its actual face"
        );
    }

    #[test]
    fn source_profile_uses_canonical_windows_tahoma_file_names() {
        let paths = WindowsTahomaPaths::under(Path::new(r"D:\Windows"));
        assert_eq!(paths.regular, PathBuf::from(r"D:\Windows\Fonts\tahoma.ttf"));
        assert_eq!(paths.bold, PathBuf::from(r"D:\Windows\Fonts\tahomabd.ttf"));
        assert_eq!(sh3d_render::JAVA_WINDOWS_UI_FONT_SIZE_PX, 11.0);
    }

    #[test]
    fn missing_local_fonts_keep_deterministic_builtin_fallbacks() {
        let directory = tempdir().expect("temporary font root");
        let paths = WindowsTahomaPaths::under(directory.path());
        let ctx = egui::Context::default();
        let profile = install_from_paths(&ctx, &paths);

        assert_eq!(
            profile,
            WindowsTahomaProfile {
                regular: LocalFontStatus::Missing,
                bold: LocalFontStatus::Missing,
            }
        );
    }

    #[test]
    fn screenshot_structure_preserves_regular_bold_and_italic_requests() {
        let regular = plan_font_id(11.0, None, false, false);
        let bold = plan_font_id(11.0, Some("Tahoma"), true, false);
        let italic = plan_font_id(11.0, Some("Tahoma"), false, true);
        let bold_italic = plan_font_id(11.0, Some("Tahoma"), true, true);

        assert_eq!(regular.family, named_family(TAHOMA_REGULAR_FAMILY));
        assert_eq!(bold.family, named_family(TAHOMA_BOLD_FAMILY));
        assert_eq!(italic.family, named_family(TAHOMA_ITALIC_FAMILY));
        assert_eq!(bold_italic.family, named_family(TAHOMA_BOLD_ITALIC_FAMILY));
        assert_eq!(regular.size, 11.0);
        assert_eq!(
            plan_font_id(11.0, Some("DialogInput"), true, true).family,
            sh3d_app::system_fonts::installed()
                .family("DialogInput", true, true)
                .unwrap_or(FontFamily::Monospace)
        );

        let directory = tempdir().expect("temporary font root");
        let ctx = egui::Context::default();
        install_from_paths(&ctx, &WindowsTahomaPaths::under(directory.path()));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.ctx().fonts_mut(|fonts| {
                fonts.layout_job(plan_text_layout_job(
                    "Tahoma profile".to_owned(),
                    bold.clone(),
                    egui::Color32::BLACK,
                    true,
                ))
            });
            assert_eq!(galley.job.sections.len(), 1);
            assert_eq!(galley.job.sections[0].format.font_id, bold);
            assert!(galley.job.sections[0].format.italics);
            assert!(galley.rect.is_finite());
        });
        output.textures_delta.clear();
    }

    #[test]
    fn malformed_local_font_is_rejected_before_egui_registration() {
        let directory = tempdir().expect("temporary font root");
        let fonts = directory.path().join("Fonts");
        fs::create_dir(&fonts).expect("font fixture directory");
        fs::write(fonts.join("tahoma.ttf"), b"not a font").expect("font fixture");
        let ctx = egui::Context::default();

        let profile = install_from_paths(&ctx, &WindowsTahomaPaths::under(directory.path()));

        assert_eq!(profile.regular, LocalFontStatus::Rejected);
        assert_eq!(profile.bold, LocalFontStatus::Missing);
    }

    #[test]
    fn locally_available_windows_faces_reach_the_egui_layout_pipeline() {
        let paths = WindowsTahomaPaths::local_system();
        let regular_exists = paths.regular.is_file();
        let bold_exists = paths.bold.is_file();
        let ctx = egui::Context::default();
        let profile = install_from_paths(&ctx, &paths);

        if regular_exists {
            assert_eq!(profile.regular, LocalFontStatus::Loaded);
        }
        if bold_exists {
            assert_eq!(profile.bold, LocalFontStatus::Loaded);
        }
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.ctx().fonts_mut(|fonts| {
                fonts.layout_job(plan_text_layout_job(
                    "Regular Bold Italic".to_owned(),
                    plan_font_id(11.0, Some("Tahoma"), true, true),
                    egui::Color32::BLACK,
                    true,
                ))
            });
            assert!(!galley.rows.is_empty());
            assert!(galley.rect.is_finite());
        });
        output.textures_delta.clear();
    }

    #[test]
    fn registered_family_order_is_tahoma_then_builtin_glyph_fallbacks() {
        let mut definitions = FontDefinitions::default();
        let original_fallbacks = definitions.families[&FontFamily::Proportional].clone();
        configure_definitions(&mut definitions, Some(vec![1, 2, 3]), Some(vec![4, 5, 6]));

        assert_eq!(
            definitions.families[&FontFamily::Proportional][0],
            TAHOMA_REGULAR_DATA
        );
        assert_eq!(
            definitions.families[&named_family(TAHOMA_BOLD_FAMILY)],
            std::iter::once(TAHOMA_BOLD_DATA.to_owned())
                .chain(original_fallbacks.iter().cloned())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            definitions.families[&named_family(TAHOMA_ITALIC_FAMILY)][0],
            TAHOMA_REGULAR_DATA
        );
    }
}
