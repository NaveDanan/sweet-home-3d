//! Persistent recent colors, textures, and accepted furniture text.

use eframe::egui;
use sh3d_catalog::PortablePreferences;
use sh3d_core::{ContentProperty, HomeTexture};
use std::path::Path;

const COLORS: &str = "furniture_recent_colors";
const TEXTURES: &str = "furniture_recent_textures";
const DIRTY: &str = "furniture_picker_history_dirty";

pub fn changed(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(DIRTY), true));
}

fn read(preferences: &PortablePreferences, folder: Option<&Path>) -> (Vec<u32>, Vec<HomeTexture>) {
    let colors = preferences
        .get("recentColors")
        .unwrap_or("")
        .split(',')
        .filter_map(|value| {
            u32::from_str_radix(
                value
                    .trim()
                    .trim_start_matches('#')
                    .trim_start_matches("0x"),
                16,
            )
            .ok()
        })
        .map(|color| color | 0xff000000)
        .take(25)
        .collect();
    let mut textures = Vec::new();
    for index in 1..=15 {
        let Some(name) = preferences.get(&format!("recentTextureName#{index}")) else {
            break;
        };
        let Some(image) = preferences.get(&format!("recentTextureImage#{index}")) else {
            continue;
        };
        let dimension = |key| {
            preferences
                .get(&format!("{key}#{index}"))
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
        };
        let (Some(width), Some(height)) = (
            dimension("recentTextureWidth"),
            dimension("recentTextureHeight"),
        ) else {
            continue;
        };
        // Java portable preferences may use file: URLs relative to their folder.
        let image = image
            .strip_prefix("file:")
            .filter(|path| !path.starts_with('/') && !Path::new(path).is_absolute())
            .and_then(|path| {
                folder.and_then(|folder| sh3d_content::file_url(folder.join(path)).ok())
            })
            .unwrap_or_else(|| image.to_owned());
        textures.push(HomeTexture {
            catalog_id: None,
            name: name.to_owned(),
            image: ContentProperty(image),
            width,
            height,
            creator: preferences
                .get(&format!("recentTextureCreator#{index}"))
                .map(str::to_owned),
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        });
    }
    (colors, textures)
}

pub fn initialize(ctx: &egui::Context, preferences: &PortablePreferences, folder: Option<&Path>) {
    let key = egui::Id::new("furniture_picker_history_loaded");
    if ctx.data(|data| data.get_temp::<bool>(key)).unwrap_or(false) {
        return;
    }
    let (colors, textures) = read(preferences, folder);
    crate::text_completion::initialize(ctx, preferences);
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new(COLORS), colors);
        data.insert_temp(egui::Id::new(TEXTURES), textures);
        data.insert_temp(key, true);
    });
}

fn write(preferences: &mut PortablePreferences, colors: &[u32], textures: &[HomeTexture]) {
    preferences.insert(
        "recentColors",
        colors
            .iter()
            .take(25)
            .map(|color| format!("#{:06X}", color & 0xffffff))
            .collect::<Vec<_>>()
            .join(","),
    );
    let keys = preferences
        .properties()
        .keys()
        .filter(|key| {
            [
                "recentTextureName#",
                "recentTextureImage#",
                "recentTextureWidth#",
                "recentTextureHeight#",
                "recentTextureCreator#",
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix))
        })
        .cloned()
        .collect::<Vec<_>>();
    for key in keys {
        preferences.remove(&key);
    }
    for (index, texture) in textures.iter().take(15).enumerate() {
        let index = index + 1;
        preferences.insert(format!("recentTextureName#{index}"), &texture.name);
        preferences.insert(format!("recentTextureImage#{index}"), &texture.image.0);
        preferences.insert(
            format!("recentTextureWidth#{index}"),
            texture.width.to_string(),
        );
        preferences.insert(
            format!("recentTextureHeight#{index}"),
            texture.height.to_string(),
        );
        if let Some(creator) = &texture.creator {
            preferences.insert(format!("recentTextureCreator#{index}"), creator);
        }
    }
}

/// Save only after an accepted picker changes the history. Keep unrelated
/// catalog and application settings intact in the shared preference store.
pub fn flush(
    ctx: &egui::Context,
    preferences: &PortablePreferences,
    folder: Option<&Path>,
) -> Result<Option<PortablePreferences>, String> {
    if !ctx
        .data(|data| data.get_temp::<bool>(egui::Id::new(DIRTY)))
        .unwrap_or(false)
    {
        return Ok(None);
    }
    let colors = ctx
        .data(|data| data.get_temp::<Vec<u32>>(egui::Id::new(COLORS)))
        .unwrap_or_default();
    let textures = ctx
        .data(|data| data.get_temp::<Vec<HomeTexture>>(egui::Id::new(TEXTURES)))
        .unwrap_or_default();
    let mut updated = preferences.clone();
    write(&mut updated, &colors, &textures);
    crate::text_completion::write(ctx, &mut updated);
    if &updated != preferences
        && let Some(folder) = folder
    {
        updated
            .write_folder_atomic(folder)
            .map_err(|error| error.to_string())?;
    }
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(DIRTY), false));
    Ok(Some(updated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_history_survives_a_new_context_and_preferences_reload() {
        let folder = tempfile::tempdir().unwrap();
        let preferences = PortablePreferences::new();
        let ctx = egui::Context::default();
        initialize(&ctx, &preferences, Some(folder.path()));
        assert!(
            flush(&ctx, &preferences, Some(folder.path()))
                .unwrap()
                .is_none()
        );
        ctx.data_mut(|data| data.insert_temp(egui::Id::new(COLORS), vec![0xff123456_u32]));
        changed(&ctx);
        flush(&ctx, &preferences, Some(folder.path()))
            .unwrap()
            .unwrap();
        let reopened = PortablePreferences::read_folder(folder.path()).unwrap();
        let ctx = egui::Context::default();
        initialize(&ctx, &reopened, Some(folder.path()));
        assert_eq!(
            ctx.data(|data| data.get_temp::<Vec<u32>>(egui::Id::new(COLORS)))
                .unwrap(),
            [0xff123456]
        );
        assert!(
            flush(&ctx, &reopened, Some(folder.path()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn java_history_round_trip_retains_unrelated_preferences_and_removes_stale_entries() {
        let mut preferences = PortablePreferences::new();
        preferences.insert("currency", "ILS");
        preferences.insert("recentColors", "#336699,#000000");
        preferences.insert("recentTextureName#1", "Oak");
        preferences.insert("recentTextureImage#1", "file:oak.png");
        preferences.insert("recentTextureWidth#1", "20");
        preferences.insert("recentTextureHeight#1", "30");
        preferences.insert("recentTextureCreator#1", "QA");
        let (colors, textures) = read(&preferences, Some(Path::new("C:/preferences")));
        assert_eq!(colors, [0xff336699, 0xff000000]);
        assert_eq!(textures[0].image.0, "file:///C:/preferences/oak.png");
        write(&mut preferences, &colors, &textures);
        assert_eq!(read(&preferences, None), (colors.clone(), textures));
        write(&mut preferences, &colors, &[]);
        assert_eq!(preferences.get("recentTextureName#1"), None);
        assert_eq!(preferences.get("recentTextureCreator#1"), None);
        assert_eq!(preferences.get("currency"), Some("ILS"));
    }
}
