use crate::action_shell::{PreferencesDialogState, ShellStrings};
use crate::dialog_theme;
use eframe::egui::{self, Align, Color32, Layout, Rect, TextureHandle, Vec2, pos2, vec2};
use sh3d_app::system_fonts;
use sh3d_catalog::PreferenceLengthUnit;

const CONTROL_WIDTH: f32 = 300.0;
const COMBO_WIDTH: f32 = 166.0;
const LENGTH_SPINNER_WIDTH: f32 = 166.0;
const CURRENCIES: &[(&str, &str)] = &[
    ("AUD", "$"),
    ("BRL", "R$"),
    ("CAD", "$"),
    ("CHF", "CHF"),
    ("CNY", "¥"),
    ("CZK", "Kč"),
    ("DKK", "kr"),
    ("EUR", "€"),
    ("GBP", "£"),
    ("HUF", "Ft"),
    ("ILS", "₪"),
    ("INR", "₹"),
    ("JPY", "¥"),
    ("KRW", "₩"),
    ("MXN", "$"),
    ("NOK", "kr"),
    ("NZD", "$"),
    ("PLN", "zł"),
    ("RUB", "₽"),
    ("SEK", "kr"),
    ("TRY", "₺"),
    ("USD", "$"),
    ("ZAR", "R"),
];

pub(crate) struct PreferencesDialogOutput {
    pub open: bool,
    pub accept: bool,
    pub cancel: bool,
}

pub(crate) fn show(
    context: &egui::Context,
    state: &mut PreferencesDialogState,
    strings: &ShellStrings,
    supported_languages: &[String],
    three_d_available: bool,
) -> PreferencesDialogOutput {
    let mut open = true;
    let mut accept = false;
    let mut cancel = false;
    dialog_theme::window(&strings.preferences_title)
        .id(egui::Id::new("preferences_dialog"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(550.0)
        .show(context, |ui| {
            dialog_theme::apply(ui);
            egui::Grid::new("preferences_grid")
                .num_columns(2)
                .spacing(Vec2::new(18.0, 5.0))
                .show(ui, |ui| {
                    form_label(ui, &strings.language_label);
                    egui::ComboBox::from_id_salt("preferences_language")
                        .width(COMBO_WIDTH)
                        .selected_text(language_name(&state.draft.language))
                        .show_ui(ui, |ui| {
                            for language in supported_languages {
                                ui.selectable_value(
                                    &mut state.draft.language,
                                    language.clone(),
                                    language_name(language),
                                );
                            }
                        });
                    ui.end_row();

                    form_label(ui, &strings.unit_label);
                    egui::ComboBox::from_id_salt("preferences_unit")
                        .width(COMBO_WIDTH)
                        .selected_text(strings.unit_name(state.draft.unit))
                        .show_ui(ui, |ui| {
                            for unit in [
                                PreferenceLengthUnit::Millimeter,
                                PreferenceLengthUnit::Centimeter,
                                PreferenceLengthUnit::Meter,
                                PreferenceLengthUnit::Inch,
                                PreferenceLengthUnit::InchFraction,
                                PreferenceLengthUnit::InchDecimals,
                                PreferenceLengthUnit::FootDecimals,
                            ] {
                                ui.selectable_value(
                                    &mut state.draft.unit,
                                    unit,
                                    strings.unit_name(unit),
                                );
                            }
                        });
                    ui.end_row();

                    form_label(ui, &strings.currency_label);
                    currency_row(ui, state, strings);
                    ui.end_row();

                    form_label(ui, &strings.furniture_catalog_view_label);
                    ui.horizontal(|ui| {
                        if dialog_theme::radio(
                            ui,
                            state.draft.furniture_catalog_viewed_in_tree,
                            &strings.category_folders,
                        )
                        .clicked()
                        {
                            state.draft.furniture_catalog_viewed_in_tree = true;
                        }
                        ui.add_space(10.0);
                        if dialog_theme::radio(
                            ui,
                            !state.draft.furniture_catalog_viewed_in_tree,
                            &strings.searchable_list,
                        )
                        .clicked()
                        {
                            state.draft.furniture_catalog_viewed_in_tree = false;
                        }
                    });
                    ui.end_row();

                    if three_d_available {
                        form_label(ui, &strings.navigation_panel_label);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.navigation_panel_visible,
                            &strings.navigation_panel_visible,
                        );
                        ui.end_row();

                        form_label(ui, &strings.editing_in_3d_view_label);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.editing_in_3d_view_enabled,
                            &strings.editing_in_3d_view_enabled,
                        );
                        ui.end_row();

                        form_label(ui, &strings.aerial_view_centered_on_selection_label);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.aerial_view_centered_on_selection_enabled,
                            &strings.aerial_view_centered_on_selection_enabled,
                        );
                        ui.end_row();

                        form_label(ui, &strings.observer_camera_selected_at_change_label);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.observer_camera_selected_at_change,
                            &strings.observer_camera_selected_at_change_enabled,
                        );
                        ui.end_row();
                    }

                    blank_row(ui, 4.0);

                    form_label(ui, &strings.magnetism_label);
                    dialog_theme::checkbox(
                        ui,
                        &mut state.draft.magnetism_enabled,
                        &strings.magnetism_enabled,
                    );
                    ui.end_row();

                    form_label(ui, &strings.rulers_label);
                    ui.horizontal(|ui| {
                        ui.set_width(CONTROL_WIDTH);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.rulers_visible,
                            &strings.rulers_visible,
                        );
                        ui.add_space(72.0);
                        dialog_theme::label(ui, &strings.grid_label);
                        dialog_theme::checkbox(
                            ui,
                            &mut state.draft.grid_visible,
                            &strings.grid_visible,
                        );
                    });
                    ui.end_row();

                    form_label(ui, &strings.default_font_name_label);
                    font_combo(ui, state, strings);
                    ui.end_row();

                    form_label(ui, &strings.furniture_icon_label);
                    ui.add_enabled_ui(three_d_available, |ui| {
                        if dialog_theme::radio(
                            ui,
                            !state.draft.furniture_viewed_from_top,
                            &strings.catalog_icons,
                        )
                        .clicked()
                        {
                            state.draft.furniture_viewed_from_top = false;
                        }
                    });
                    ui.end_row();

                    form_label(ui, "");
                    ui.add_enabled_ui(three_d_available, |ui| {
                        ui.horizontal(|ui| {
                            if dialog_theme::radio(
                                ui,
                                state.draft.furniture_viewed_from_top,
                                &strings.top_view,
                            )
                            .clicked()
                            {
                                state.draft.furniture_viewed_from_top = true;
                            }
                            if three_d_available {
                                ui.add_space(18.0);
                                dialog_theme::label(ui, &strings.icon_size_label);
                                ui.add_enabled_ui(state.draft.furniture_viewed_from_top, |ui| {
                                    let mut sizes = vec![128, 256, 512, 1024];
                                    if !sizes.contains(&state.draft.furniture_model_icon_size) {
                                        sizes.push(state.draft.furniture_model_icon_size);
                                        sizes.sort_unstable();
                                    }
                                    egui::ComboBox::from_id_salt("preferences_icon_size")
                                        .width(92.0)
                                        .selected_text(format!(
                                            "{}×{}",
                                            state.draft.furniture_model_icon_size,
                                            state.draft.furniture_model_icon_size
                                        ))
                                        .show_ui(ui, |ui| {
                                            for size in sizes {
                                                ui.selectable_value(
                                                    &mut state.draft.furniture_model_icon_size,
                                                    size,
                                                    format!("{size}×{size}"),
                                                );
                                            }
                                        });
                                });
                            }
                        });
                    });
                    ui.end_row();

                    blank_row(ui, 4.0);

                    form_label(ui, &strings.room_rendering_label);
                    ui.horizontal(|ui| {
                        if dialog_theme::radio(
                            ui,
                            !state.draft.room_floor_colored_or_textured,
                            &strings.monochrome,
                        )
                        .clicked()
                        {
                            state.draft.room_floor_colored_or_textured = false;
                        }
                        ui.add_space(10.0);
                        if dialog_theme::radio(
                            ui,
                            state.draft.room_floor_colored_or_textured,
                            &strings.floor_color_or_texture,
                        )
                        .clicked()
                        {
                            state.draft.room_floor_colored_or_textured = true;
                        }
                    });
                    ui.end_row();

                    form_label(ui, &strings.new_wall_pattern_label);
                    wall_pattern_combo(ui, context, &mut state.draft.new_wall_pattern);
                    ui.end_row();

                    let unit = state.draft.unit;
                    form_label(ui, &strings.new_wall_thickness_label);
                    length_spinner(ui, &mut state.draft.new_wall_thickness, unit);
                    ui.end_row();

                    form_label(ui, &strings.new_wall_height_label);
                    length_spinner(ui, &mut state.draft.new_wall_height, unit);
                    ui.end_row();

                    form_label(ui, &strings.new_floor_thickness_label);
                    length_spinner(ui, &mut state.draft.new_floor_thickness, unit);
                    ui.end_row();
                });

            ui.add_space(8.0);
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.horizontal(|ui| {
                    let mut enabled = state.draft.auto_save_delay_for_recovery_ms > 0;
                    if dialog_theme::checkbox(
                        ui,
                        &mut enabled,
                        &strings.auto_save_delay_for_recovery,
                    )
                    .clicked()
                    {
                        state.draft.auto_save_delay_for_recovery_ms = if enabled {
                            state.recovery_minutes * 60_000
                        } else {
                            0
                        };
                    }
                    ui.add_enabled_ui(enabled, |ui| {
                        let mut minutes = state.recovery_minutes as f32;
                        if dialog_theme::spinner_decimals(
                            ui,
                            64.0,
                            &mut minutes,
                            1.0..=60.0,
                            5.0,
                            Some(0),
                        )
                        .changed()
                        {
                            state.recovery_minutes = minutes.round() as u32;
                            state.draft.auto_save_delay_for_recovery_ms =
                                state.recovery_minutes * 60_000;
                        }
                    });
                    dialog_theme::label(ui, &strings.auto_save_delay_for_recovery_unit);
                });
                ui.add_space(7.0);
                if dialog_theme::button(ui, &strings.reset_displayed_action_tips).clicked() {
                    state.draft.ignored_action_tips.clear();
                }
            });

            if let Some(error) = state.error.as_deref() {
                ui.add_space(6.0);
                ui.colored_label(dialog_theme::palette().error_text, error);
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                cancel = dialog_theme::button_sized(ui, 88.0, &strings.cancel).clicked();
                accept = dialog_theme::primary_button_sized(ui, 88.0, &strings.ok).clicked();
            });
        });
    PreferencesDialogOutput {
        open,
        accept,
        cancel,
    }
}

fn form_label(ui: &mut egui::Ui, text: &str) {
    dialog_theme::label(ui, text);
}

fn blank_row(ui: &mut egui::Ui, height: f32) {
    ui.label("");
    ui.add_space(height);
    ui.end_row();
}

fn currency_row(ui: &mut egui::Ui, state: &mut PreferencesDialogState, strings: &ShellStrings) {
    ui.horizontal(|ui| {
        let selected_text = state
            .draft
            .currency
            .as_deref()
            .map(currency_name)
            .unwrap_or_else(|| strings.no_currency.clone());
        let current = state.draft.currency.clone();
        egui::ComboBox::from_id_salt("preferences_currency")
            .width(COMBO_WIDTH)
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.draft.currency, None, &strings.no_currency);
                if let Some(code) = current.as_deref()
                    && !CURRENCIES.iter().any(|(candidate, _)| *candidate == code)
                {
                    ui.selectable_value(&mut state.draft.currency, Some(code.to_owned()), code);
                }
                for (code, _) in CURRENCIES {
                    ui.selectable_value(
                        &mut state.draft.currency,
                        Some((*code).to_owned()),
                        currency_name(code),
                    );
                }
            });
        if state.draft.currency.is_none() {
            state.draft.value_added_tax_enabled = false;
        }
        ui.add_enabled_ui(state.draft.currency.is_some(), |ui| {
            dialog_theme::checkbox(
                ui,
                &mut state.draft.value_added_tax_enabled,
                &strings.value_added_tax_enabled,
            );
        });
    });
}

fn currency_name(code: &str) -> String {
    CURRENCIES
        .iter()
        .find_map(|(candidate, symbol)| {
            (*candidate == code).then(|| format!("{candidate} {symbol}"))
        })
        .unwrap_or_else(|| code.to_owned())
}

fn font_combo(ui: &mut egui::Ui, state: &mut PreferencesDialogState, strings: &ShellStrings) {
    let fonts = system_fonts::installed();
    let selected = state
        .draft
        .default_font_name
        .as_deref()
        .unwrap_or(&strings.system_default_font_name);
    let current = state.draft.default_font_name.clone();
    egui::ComboBox::from_id_salt("preferences_default_font")
        .width(267.0)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut state.draft.default_font_name,
                None,
                &strings.system_default_font_name,
            );
            if let Some(name) = current.as_deref()
                && !fonts
                    .families()
                    .iter()
                    .any(|family| family.eq_ignore_ascii_case(name))
            {
                ui.selectable_value(
                    &mut state.draft.default_font_name,
                    Some(name.to_owned()),
                    name,
                );
            }
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for name in fonts.families() {
                        ui.selectable_value(
                            &mut state.draft.default_font_name,
                            Some(name.clone()),
                            name,
                        );
                    }
                });
        });
}

fn wall_pattern_combo(ui: &mut egui::Ui, context: &egui::Context, selected: &mut String) {
    let response = egui::ComboBox::from_id_salt("preferences_wall_pattern")
        .width(88.0)
        .selected_text("             ")
        .show_ui(ui, |ui| {
            for name in sh3d_render::WALL_PATTERN_NAMES {
                let response = ui.selectable_label(*selected == name, "             ");
                paint_pattern_preview(ui, context, name, response.rect.shrink2(vec2(7.0, 3.0)));
                if response.clicked() {
                    *selected = name.to_owned();
                    ui.close();
                }
            }
        })
        .response;
    paint_pattern_preview(
        ui,
        context,
        selected,
        Rect::from_min_max(
            pos2(response.rect.left() + 8.0, response.rect.top() + 5.0),
            pos2(response.rect.right() - 22.0, response.rect.bottom() - 5.0),
        ),
    );
}

fn paint_pattern_preview(ui: &egui::Ui, context: &egui::Context, name: &str, rect: Rect) {
    let Some(texture) = pattern_texture(context, name) else {
        return;
    };
    ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::BLACK,
    );
}

fn pattern_texture(context: &egui::Context, name: &str) -> Option<TextureHandle> {
    let id = egui::Id::new(("preferences_wall_pattern_texture", name));
    if let Some(texture) = context.data(|data| data.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let image = sh3d_render::wall_pattern_image(name)
        .or_else(|| sh3d_render::wall_pattern_image(sh3d_render::DEFAULT_WALL_PATTERN))?;
    const WIDTH: usize = 60;
    const HEIGHT: usize = 20;
    let source_width = image.width_px as usize;
    let source_height = image.height_px as usize;
    let mut tiled = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let source = ((y % source_height) * source_width + (x % source_width)) * 4;
            tiled.extend_from_slice(&image.rgba8[source..source + 4]);
        }
    }
    let color_image = egui::ColorImage::from_rgba_unmultiplied([WIDTH, HEIGHT], &tiled);
    let texture = context.load_texture(
        format!("preferences-wall-pattern-{name}"),
        color_image,
        egui::TextureOptions::NEAREST,
    );
    context.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}

fn length_spinner(ui: &mut egui::Ui, centimeters: &mut f32, unit: PreferenceLengthUnit) {
    let mut display = centimeters_to_unit(*centimeters, unit);
    let minimum = centimeters_to_unit(0.01, unit);
    let maximum = centimeters_to_unit(100_000.0, unit);
    let (speed, min_decimals, max_decimals) = match unit {
        PreferenceLengthUnit::Millimeter => (1.0, 0, 1),
        PreferenceLengthUnit::Centimeter => (0.5, 0, 2),
        PreferenceLengthUnit::Meter => (0.01, 2, 2),
        PreferenceLengthUnit::Inch
        | PreferenceLengthUnit::InchFraction
        | PreferenceLengthUnit::InchDecimals => (0.125, 0, 3),
        PreferenceLengthUnit::FootDecimals => (0.01, 0, 3),
    };
    if dialog_theme::spinner_decimals_with_precision(
        ui,
        LENGTH_SPINNER_WIDTH,
        &mut display,
        minimum..=maximum,
        speed,
        min_decimals,
        Some(max_decimals),
        false,
    )
    .changed()
    {
        *centimeters = unit_to_centimeters(display, unit);
    }
}

fn centimeters_to_unit(value: f32, unit: PreferenceLengthUnit) -> f32 {
    match unit {
        PreferenceLengthUnit::Millimeter => value * 10.0,
        PreferenceLengthUnit::Centimeter => value,
        PreferenceLengthUnit::Meter => value / 100.0,
        PreferenceLengthUnit::Inch
        | PreferenceLengthUnit::InchFraction
        | PreferenceLengthUnit::InchDecimals => value / 2.54,
        PreferenceLengthUnit::FootDecimals => value / 30.48,
    }
}

fn unit_to_centimeters(value: f32, unit: PreferenceLengthUnit) -> f32 {
    match unit {
        PreferenceLengthUnit::Millimeter => value / 10.0,
        PreferenceLengthUnit::Centimeter => value,
        PreferenceLengthUnit::Meter => value * 100.0,
        PreferenceLengthUnit::Inch
        | PreferenceLengthUnit::InchFraction
        | PreferenceLengthUnit::InchDecimals => value * 2.54,
        PreferenceLengthUnit::FootDecimals => value * 30.48,
    }
}

fn language_name(code: &str) -> &str {
    match code {
        "bg" => "Български",
        "cs" => "Čeština",
        "de" => "Deutsch",
        "el" => "Ελληνικά",
        "en" => "English",
        "es" => "Español",
        "fr" => "Français",
        "hu" => "Magyar",
        "it" => "Italiano",
        "ja" => "日本語",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt" => "Português",
        "pt_BR" => "Português (Brasil)",
        "ru" => "Русский",
        "sv" => "Svenska",
        "vi" => "Tiếng Việt",
        "zh_CN" => "中文（简体）",
        "zh_TW" => "中文（繁體）",
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_names_and_length_units_match_dialog_values() {
        assert_eq!(language_name("en"), "English");
        assert_eq!(language_name("pt_BR"), "Português (Brasil)");
        assert_eq!(language_name("future"), "future");
        for unit in [
            PreferenceLengthUnit::Millimeter,
            PreferenceLengthUnit::Centimeter,
            PreferenceLengthUnit::Meter,
            PreferenceLengthUnit::Inch,
            PreferenceLengthUnit::InchFraction,
            PreferenceLengthUnit::InchDecimals,
            PreferenceLengthUnit::FootDecimals,
        ] {
            let displayed = centimeters_to_unit(270.0, unit);
            assert!((unit_to_centimeters(displayed, unit) - 270.0).abs() < 0.001);
        }
    }
}
