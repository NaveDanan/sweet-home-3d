//! Installed font families and on-demand physical faces for plan text.
//!
//! Discovery runs once at startup. Only faces used by a home are read into egui;
//! opening a picker or repainting a plan never rescans the font directories.

use eframe::egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use eframe::egui::{self, FontData, FontFamily};
use fontdb::{Database, Family, Query, Style, Weight};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

pub struct SystemFonts {
    database: Database,
    families: Vec<String>,
    faces: BTreeMap<(String, bool, bool), fontdb::ID>,
    data: Mutex<BTreeMap<fontdb::ID, Arc<FontData>>>,
    italic_families: BTreeSet<String>,
}

pub fn installed() -> &'static SystemFonts {
    static FONTS: OnceLock<SystemFonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let database = sh3d_render::text_fonts::installed_font_database().clone();
        SystemFonts::from_database(database)
    })
}

impl SystemFonts {
    fn from_database(database: Database) -> Self {
        let mut names = database
            .faces()
            .filter_map(|face| face.families.first())
            .map(|(name, _)| name.clone())
            .collect::<BTreeSet<_>>();
        let mut faces = BTreeMap::new();
        for name in &names {
            for bold in [false, true] {
                for italic in [false, true] {
                    if let Some(id) = database.query(&Query {
                        families: &[Family::Name(name)],
                        weight: if bold { Weight::BOLD } else { Weight::NORMAL },
                        style: if italic { Style::Italic } else { Style::Normal },
                        ..Query::default()
                    }) {
                        faces.insert((name.to_lowercase(), bold, italic), id);
                    }
                }
            }
        }
        // Java exposes these five logical families alongside physical names.
        for (logical, physical) in [
            ("Dialog", "Arial"),
            ("DialogInput", "Courier New"),
            ("SansSerif", "Arial"),
            ("Serif", "Times New Roman"),
            ("Monospaced", "Courier New"),
        ] {
            names.insert(logical.to_owned());
            for bold in [false, true] {
                for italic in [false, true] {
                    if let Some(id) = faces.get(&(physical.to_lowercase(), bold, italic)).copied() {
                        faces.insert((logical.to_lowercase(), bold, italic), id);
                    }
                }
            }
        }
        let italic_families = database
            .faces()
            .filter(|face| face.style != Style::Normal)
            .map(|face| format!("sh3d_system_{}", face.id))
            .collect();
        Self {
            database,
            families: names.into_iter().collect(),
            faces,
            data: Mutex::new(BTreeMap::new()),
            italic_families,
        }
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    pub fn configure_families(&self, definitions: &mut egui::FontDefinitions) {
        let fallback = definitions
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        for id in self.faces.values() {
            definitions.families.insert(
                FontFamily::Name(format!("sh3d_system_{id}").into()),
                fallback.clone(),
            );
        }
    }

    pub fn is_italic_face(&self, family: &FontFamily) -> bool {
        match family {
            FontFamily::Name(name) => self.italic_families.contains(name.as_ref()),
            _ => false,
        }
    }

    fn face(&self, name: &str, bold: bool, italic: bool) -> Option<fontdb::ID> {
        self.faces
            .get(&(name.to_lowercase(), bold, italic))
            .copied()
    }

    pub fn family(&self, name: &str, bold: bool, italic: bool) -> Option<FontFamily> {
        self.face(name, bold, italic)
            .map(|id| FontFamily::Name(format!("sh3d_system_{id}").into()))
    }

    fn data(&self, id: fontdb::ID) -> Option<Arc<FontData>> {
        let mut cache = self.data.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(data) = cache.get(&id) {
            return Some(Arc::clone(data));
        }
        let data = Arc::new(self.database.with_face_data(id, |bytes, index| {
            let mut data = FontData::from_owned(bytes.to_vec());
            data.index = index;
            data
        })?);
        cache.insert(id, Arc::clone(&data));
        Some(data)
    }

    /// Adds only a requested face. Call before plan painting; return true to
    /// discard this pass so egui activates the face before it is first used.
    pub fn prepare(&self, ctx: &egui::Context, name: &str, bold: bool, italic: bool) -> bool {
        let Some(id) = self.face(name, bold, italic) else {
            return false;
        };
        let key = format!("sh3d_system_{id}");
        let cache_id = egui::Id::new(("installed_plan_face", &key));
        if ctx
            .data(|data| data.get_temp::<bool>(cache_id))
            .unwrap_or(false)
        {
            return false;
        }
        let Some(data) = self.data(id) else {
            return false;
        };
        ctx.add_font(FontInsert {
            name: key.clone(),
            data: (*data).clone(),
            families: vec![InsertFontFamily {
                family: FontFamily::Name(key.into()),
                priority: FontPriority::Highest,
            }],
        });
        ctx.data_mut(|data| data.insert_temp(cache_id, true));
        true
    }
}

impl sh3d_render::PlanFontMetricsProvider for SystemFonts {
    fn line_metrics(
        &self,
        request: &sh3d_render::PlanFontRequest,
    ) -> sh3d_render::PlanFontLineMetrics {
        let fallback = sh3d_render::WINDOWS_TAHOMA_FONT_METRICS.line_metrics(request);
        let Some(name) = request.family.as_deref() else {
            return fallback;
        };
        let Some(data) = self
            .face(name, request.bold, request.italic)
            .and_then(|id| self.data(id))
        else {
            return fallback;
        };
        let Ok(face) = ttf_parser::Face::parse(&data.font, data.index) else {
            return fallback;
        };
        let scale = request.size / f32::from(face.units_per_em());
        sh3d_render::PlanFontLineMetrics {
            ascent: (f32::from(face.ascender()) * scale).ceil(),
            descent: (-f32::from(face.descender()) * scale).ceil(),
            leading: (f32::from(face.line_gap()) * scale).max(0.0).ceil(),
        }
    }

    fn string_width(&self, request: &sh3d_render::PlanFontRequest, text: &str) -> f32 {
        let fallback = || sh3d_render::WINDOWS_TAHOMA_FONT_METRICS.string_width(request, text);
        let Some(name) = request.family.as_deref() else {
            return fallback();
        };
        let Some(data) = self
            .face(name, request.bold, request.italic)
            .and_then(|id| self.data(id))
        else {
            return fallback();
        };
        let Ok(face) = ttf_parser::Face::parse(&data.font, data.index) else {
            return fallback();
        };
        let scale = request.size / f32::from(face.units_per_em());
        text.chars()
            .map(|character| {
                face.glyph_index(character)
                    .and_then(|glyph| face.glyph_hor_advance(glyph))
                    .map_or_else(
                        || {
                            sh3d_render::WINDOWS_TAHOMA_FONT_METRICS
                                .string_width(request, &character.to_string())
                        },
                        |advance| (f32::from(advance) * scale).round(),
                    )
            })
            .sum()
    }
}

pub fn prepare_home(ctx: &egui::Context, home: &sh3d_core::Home) -> bool {
    fn style(ctx: &egui::Context, style: Option<&sh3d_core::TextStyle>) -> bool {
        style
            .and_then(|style| style.font_name.as_ref().map(|name| (style, name)))
            .is_some_and(|(style, name)| installed().prepare(ctx, name, style.bold, style.italic))
    }
    fn furniture(ctx: &egui::Context, items: &[sh3d_core::HomePieceOfFurniture]) -> bool {
        let mut added = false;
        for item in items {
            added |= style(ctx, item.name_style.as_ref());
            added |= furniture(ctx, &item.children);
        }
        added
    }
    let mut added = furniture(ctx, &home.furniture);
    for item in &home.labels {
        added |= style(ctx, item.style.as_ref());
    }
    for item in &home.rooms {
        added |= style(ctx, item.name_style.as_ref());
        added |= style(ctx, item.area_style.as_ref());
    }
    for item in &home.dimension_lines {
        added |= style(ctx, item.length_style.as_ref());
    }
    if added {
        ctx.request_discard("Activate the home's installed fonts");
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn installed_font_catalog_has_physical_and_logical_families_and_real_style_faces() {
        let fonts = installed();
        assert!(fonts.families().len() > 20);
        for name in ["Arial", "Times New Roman", "Tahoma", "Serif", "DialogInput"] {
            assert!(
                fonts.families().iter().any(|family| family == name),
                "{name}"
            );
        }
        assert_ne!(
            fonts.family("Arial", false, false),
            fonts.family("Times New Roman", false, false)
        );
        assert_ne!(
            fonts.family("Arial", false, false),
            fonts.family("Arial", false, true)
        );
        assert!(fonts.family("Unavailable font 123", false, false).is_none());
        let ctx = egui::Context::default();
        assert!(fonts.prepare(&ctx, "Times New Roman", false, false));
        assert!(!fonts.prepare(&ctx, "Times New Roman", false, false));
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.painter().layout_no_wrap(
                "Serif text".into(),
                egui::FontId::new(24.0, fonts.family("Times New Roman", false, false).unwrap()),
                egui::Color32::BLACK,
            );
            assert!(galley.rect.width() > 0.0);
        });
    }
}
