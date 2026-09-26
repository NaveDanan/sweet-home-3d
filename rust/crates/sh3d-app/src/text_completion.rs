//! Java-style furniture text completion and its portable preference history.

use eframe::egui::{self, Response, Ui};
use sh3d_catalog::PortablePreferences;
use sh3d_i18n::{LocaleId, TertiaryCollator};

pub const NAME: &str = "HomePieceOfFurnitureName";
pub const DESCRIPTION: &str = "HomePieceOfFurnitureDescription";
const LANGUAGE: &str = "furniture_completion_language";

fn key(property: &str) -> egui::Id {
    egui::Id::new(("furniture_text_completion", property))
}

pub fn initialize(ctx: &egui::Context, preferences: &PortablePreferences) {
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new(LANGUAGE),
            preferences.get("language").unwrap_or("en").to_owned(),
        );
        for property in [NAME, DESCRIPTION] {
            let values = preferences
                .properties()
                .iter()
                .find_map(|(name, value)| {
                    let index = name.strip_prefix("autoCompletionProperty#")?;
                    (value == property)
                        .then(|| preferences.get(&format!("autoCompletionStrings#{index}")))
                        .flatten()
                })
                .unwrap_or("")
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            data.insert_temp(key(property), values);
        }
    });
}

/// Called only after successfully accepting the furniture dialog, including an
/// unchanged value. Cancel and validation errors must never add suggestions.
pub fn remember(ctx: &egui::Context, property: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let changed = ctx.data_mut(|data| {
        let values = data.get_temp_mut_or_default::<Vec<String>>(key(property));
        if values.iter().any(|value| value == text) {
            false
        } else {
            values.insert(0, text.to_owned());
            true
        }
    });
    if changed {
        crate::picker_history::changed(ctx);
    }
}

pub fn write(ctx: &egui::Context, preferences: &mut PortablePreferences) {
    for property in [NAME, DESCRIPTION] {
        let values = ctx
            .data(|data| data.get_temp::<Vec<String>>(key(property)))
            .unwrap_or_default();
        if values.is_empty() {
            continue;
        }
        let existing = preferences.properties().iter().find_map(|(name, value)| {
            (value == property)
                .then(|| {
                    name.strip_prefix("autoCompletionProperty#")?
                        .parse::<usize>()
                        .ok()
                })
                .flatten()
        });
        let index = existing.unwrap_or_else(|| {
            (1..)
                .find(|index| {
                    preferences
                        .get(&format!("autoCompletionProperty#{index}"))
                        .is_none()
                })
                .unwrap()
        });
        let mut encoded = String::new();
        let mut utf16_length = 0;
        for value in values.iter().take(1000) {
            let length = value.encode_utf16().count();
            if !value.contains(',') && utf16_length + length + 1 <= 8192 {
                if !encoded.is_empty() {
                    encoded.push(',');
                    utf16_length += 1;
                }
                encoded.push_str(value);
                utf16_length += length;
            }
        }
        preferences.insert(format!("autoCompletionProperty#{index}"), property);
        preferences.insert(format!("autoCompletionStrings#{index}"), encoded);
    }
}

/// Complete insertion at the end of a field and select only the suggested
/// suffix. Deletion and insertion in the middle keep the user's text verbatim.
pub fn complete(ui: &Ui, response: &Response, text: &mut String, property: &str) {
    if !response.changed() || !response.has_focus() || text.is_empty() || text.contains('\n') {
        return;
    }
    let insertion = ui.input(|input| input.events.iter().any(|event| {
        matches!(event, egui::Event::Text(value) | egui::Event::Paste(value) if !value.is_empty() && !value.contains('\n'))
    }));
    if !insertion {
        return;
    }
    let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) else {
        return;
    };
    let length = text.chars().count();
    if !state.cursor.char_range().is_some_and(|range| {
        range.is_empty() && range.primary.index == egui::text::CharIndex(length)
    }) {
        return;
    }
    let values = ui
        .ctx()
        .data(|data| data.get_temp::<Vec<String>>(key(property)))
        .unwrap_or_default();
    let language = ui
        .ctx()
        .data(|data| data.get_temp::<String>(egui::Id::new(LANGUAGE)))
        .unwrap_or_else(|| "en".to_owned());
    let collator = LocaleId::parse(&language)
        .ok()
        .and_then(|locale| TertiaryCollator::new(&locale).ok());
    let prefix = text.to_lowercase();
    let completion = values
        .iter()
        .filter(|value| value.to_lowercase().starts_with(&prefix))
        .min_by(|left, right| {
            collator
                .as_ref()
                .map_or_else(|| left.cmp(right), |collator| collator.compare(left, right))
        });
    if let Some(completion) = completion {
        text.extend(completion.chars().skip(length));
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(length),
                egui::text::CCursor::new(text.chars().count()),
            )));
        state.store(ui.ctx(), response.id);
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_names_and_descriptions_survive_restart_without_replacing_other_histories() {
        let folder = tempfile::tempdir().unwrap();
        let mut preferences = PortablePreferences::new();
        preferences.insert("autoCompletionProperty#1", "RoomName");
        preferences.insert("autoCompletionStrings#1", "Kitchen,Bedroom");
        preferences.insert("currency", "ILS");
        let ctx = egui::Context::default();
        crate::picker_history::initialize(&ctx, &preferences, Some(folder.path()));
        assert!(
            crate::picker_history::flush(&ctx, &preferences, Some(folder.path()))
                .unwrap()
                .is_none()
        );
        remember(&ctx, NAME, "Sliding doors");
        remember(&ctx, NAME, "Sliding doors");
        remember(&ctx, DESCRIPTION, "Wooden frame");
        remember(&ctx, NAME, "   ");
        crate::picker_history::flush(&ctx, &preferences, Some(folder.path())).unwrap();
        let loaded = PortablePreferences::read_folder(folder.path()).unwrap();
        assert_eq!(
            loaded.get("autoCompletionStrings#1"),
            Some("Kitchen,Bedroom")
        );
        assert_eq!(loaded.get("currency"), Some("ILS"));
        let reopened = egui::Context::default();
        initialize(&reopened, &loaded);
        assert_eq!(
            reopened
                .data(|data| data.get_temp::<Vec<String>>(key(NAME)))
                .unwrap(),
            vec!["Sliding doors"]
        );
        assert_eq!(
            reopened
                .data(|data| data.get_temp::<Vec<String>>(key(DESCRIPTION)))
                .unwrap(),
            vec!["Wooden frame"]
        );
    }

    #[test]
    fn completion_selects_suffix_preserves_typed_case_and_does_not_undo_backspace() {
        let ctx = egui::Context::default();
        initialize(&ctx, &PortablePreferences::new());
        remember(&ctx, NAME, "Sliding window");
        remember(&ctx, NAME, "Sliding doors");
        let mut text = String::new();
        let draw = |ui: &mut Ui, text: &mut String| {
            let response = crate::dialog_theme::text_field(ui, 220.0, text);
            complete(ui, &response, text, NAME);
            response
        };
        let _ = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &mut text).request_focus();
        });
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Text("sli".into()));
        let _ = ctx.run_ui(input, |ui| {
            let response = draw(ui, &mut text);
            let range = egui::TextEdit::load_state(ui.ctx(), response.id)
                .unwrap()
                .cursor
                .char_range()
                .unwrap();
            assert_eq!(
                range.as_sorted_char_range(),
                egui::text::CharIndex(3)..egui::text::CharIndex(13)
            );
        });
        assert_eq!(text, "sliding doors");
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Text("p".into()));
        let _ = ctx.run_ui(input, |ui| {
            draw(ui, &mut text);
        });
        assert_eq!(text, "slip");
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let _ = ctx.run_ui(input, |ui| {
            draw(ui, &mut text);
        });
        assert_eq!(text, "sli");
    }
}
