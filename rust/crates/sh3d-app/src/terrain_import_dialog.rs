use super::*;
use sh3d_app::terrain_workspace::detect_survey_settings;
use sh3d_core::terrain::{
    ImportSettings, LayerRole, LengthUnit, PlanPoint, SurveyAxes, SurveyDatum, SurveyFormat,
    SurveyImportRecord, Terrain, TerrainSource,
};
use sh3d_terrain::import::{ImportPreview, preview, simplify_contour};

pub(super) struct TerrainImportDialog {
    file_name: String,
    content: String,
    format: SurveyFormat,
    settings: ImportSettings,
    datum: SurveyDatum,
    preview: Option<ImportPreview>,
    profile: Vec<[f64; 2]>,
    simplify: bool,
    simplify_tolerance_cm: f64,
    error: Option<String>,
}

pub(super) enum TerrainImportOutcome {
    None,
    Closed,
    Import {
        record: SurveyImportRecord,
        source: TerrainSource,
        datum: SurveyDatum,
    },
}

impl TerrainImportDialog {
    pub(super) fn from_path(
        path: &Path,
        datum: SurveyDatum,
        terrain: Option<&Terrain>,
    ) -> Result<Self, String> {
        let content = std::fs::read_to_string(path)
            .map_err(|error| format!("Couldn't read {}: {error}", path.display()))?;
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let (format, settings) = detect_survey_settings(&file_name, &content);
        let mut dialog = Self {
            file_name,
            content,
            format,
            settings,
            datum,
            preview: None,
            profile: Vec::new(),
            simplify: false,
            simplify_tolerance_cm: 5.0,
            error: None,
        };
        dialog.refresh(terrain);
        Ok(dialog)
    }

    fn refresh(&mut self, terrain: Option<&Terrain>) {
        match preview(
            &self.file_name,
            &self.content,
            self.format,
            &self.settings,
            &self.datum,
            terrain,
        ) {
            Ok(mut preview) => {
                if self.simplify {
                    for contour in &mut preview.source.contours {
                        contour.path.points = simplify_contour(
                            &contour.path.points,
                            contour.path.closed,
                            self.simplify_tolerance_cm,
                        );
                    }
                }
                self.profile = diagonal_profile(&preview);
                self.preview = Some(preview);
                self.error = None;
            }
            Err(issue) => {
                self.preview = None;
                self.profile.clear();
                self.error = Some(issue.message);
            }
        }
    }

    fn import_parts(&self) -> Option<(SurveyImportRecord, TerrainSource, SurveyDatum)> {
        let preview = self.preview.as_ref()?;
        let mut datum = self.datum.clone();
        datum.survey_units = self.settings.units;
        Some((preview.record.clone(), preview.source.clone(), datum))
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        terrain: Option<&Terrain>,
    ) -> TerrainImportOutcome {
        let mut open = true;
        let mut commit = false;
        let mut cancel = false;
        let mut refresh = false;
        let mut window = dialog_theme::window("Import Survey")
            .id(egui::Id::new("terrain_import_dialog"))
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(820.0, 760.0));
        if let Some(position) = ctx
            .input(|input| input.viewport().inner_rect)
            .map(|rect| rect.min + Vec2::new(36.0, 72.0))
        {
            window = window.current_pos(position);
        }
        window.show(ctx, |ui| {
            dialog_theme::apply(ui);
            ui.heading(format!("Survey source — {}", self.file_name));
            ui.label(
                "The raw file and these settings are stored in the home for lossless reimport.",
            );
            ui.separator();

            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.group(|ui| {
                    ui.strong("Format and columns");
                    egui::Grid::new("terrain_import_columns")
                        .num_columns(2)
                        .spacing([12.0, 7.0])
                        .show(ui, |ui| {
                            ui.label("Format");
                            egui::ComboBox::from_id_salt("terrain_import_format")
                                .selected_text(format_label(self.format))
                                .show_ui(ui, |ui| {
                                    for format in
                                        [SurveyFormat::Csv, SurveyFormat::Xyz, SurveyFormat::Dxf]
                                    {
                                        refresh |= ui
                                            .selectable_value(
                                                &mut self.format,
                                                format,
                                                format_label(format),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label("Units");
                            egui::ComboBox::from_id_salt("terrain_import_units")
                                .selected_text(self.settings.units.label())
                                .show_ui(ui, |ui| {
                                    for unit in LengthUnit::ALL {
                                        refresh |= ui
                                            .selectable_value(
                                                &mut self.settings.units,
                                                unit,
                                                unit.label(),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            if self.format != SurveyFormat::Dxf {
                                ui.label("Delimiter");
                                egui::ComboBox::from_id_salt("terrain_import_delimiter")
                                    .selected_text(delimiter_label(self.settings.delimiter))
                                    .show_ui(ui, |ui| {
                                        for (delimiter, label) in [
                                            (None, "Auto"),
                                            (Some(','), "Comma"),
                                            (Some(';'), "Semicolon"),
                                            (Some('\t'), "Tab"),
                                            (Some(' '), "Whitespace"),
                                        ] {
                                            refresh |= ui
                                                .selectable_value(
                                                    &mut self.settings.delimiter,
                                                    delimiter,
                                                    label,
                                                )
                                                .changed();
                                        }
                                    });
                                ui.end_row();
                                ui.label("Header row");
                                refresh |= ui
                                    .checkbox(
                                        &mut self.settings.has_header,
                                        "First row is headings",
                                    )
                                    .changed();
                                ui.end_row();
                                for (label, value) in [
                                    ("X / easting column", &mut self.settings.x_column),
                                    ("Y / northing column", &mut self.settings.y_column),
                                    ("Z / elevation column", &mut self.settings.z_column),
                                ] {
                                    ui.label(label);
                                    refresh |= ui
                                        .add(
                                            egui::DragValue::new(value)
                                                .range(0..=1024)
                                                .prefix("# "),
                                        )
                                        .on_hover_text("Zero-based column number")
                                        .changed();
                                    ui.end_row();
                                }
                                let mut has_code = self.settings.code_column.is_some();
                                ui.label("Point-code column");
                                ui.horizontal(|ui| {
                                    refresh |= ui.checkbox(&mut has_code, "Use").changed();
                                    if has_code {
                                        let value = self.settings.code_column.get_or_insert(3);
                                        refresh |= ui
                                            .add(
                                                egui::DragValue::new(value)
                                                    .range(0..=1024)
                                                    .prefix("# "),
                                            )
                                            .changed();
                                    } else {
                                        self.settings.code_column = None;
                                    }
                                });
                                ui.end_row();
                                ui.label("Coordinate order");
                                refresh |= ui
                                    .checkbox(
                                        &mut self.settings.swap_xy,
                                        "Northing / Y appears before easting / X",
                                    )
                                    .changed();
                                ui.end_row();
                                let mut excluded = self.settings.excluded_codes.join(", ");
                                ui.label("Excluded point codes");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut excluded)
                                            .hint_text("ROOF, WALLTOP, ANNO")
                                            .desired_width(300.0),
                                    )
                                    .on_hover_text("Comma-separated; matching ignores case")
                                    .lost_focus()
                                {
                                    self.settings.excluded_codes = excluded
                                        .split(',')
                                        .map(str::trim)
                                        .filter(|value| !value.is_empty())
                                        .map(ToOwned::to_owned)
                                        .collect();
                                    refresh = true;
                                }
                                ui.end_row();
                            }
                        });
                });

                ui.add_space(6.0);
                ui.group(|ui| {
                    ui.strong("Survey datum and coordinate transform");
                    egui::Grid::new("terrain_import_datum")
                        .num_columns(2)
                        .spacing([12.0, 7.0])
                        .show(ui, |ui| {
                            let mut reference_m = self.datum.reference_elevation_cm / 100.0;
                            ui.label("Building zero — absolute elevation");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut reference_m)
                                        .speed(0.01)
                                        .suffix(" m"),
                                )
                                .on_hover_text(
                                    "Absolute elevation represented by model elevation +0.00",
                                )
                                .changed()
                            {
                                self.datum.reference_elevation_cm = reference_m * 100.0;
                                refresh = true;
                            }
                            ui.end_row();
                            ui.label("Survey origin easting");
                            refresh |= ui
                                .add(
                                    egui::DragValue::new(&mut self.datum.survey_origin[0])
                                        .speed(0.1),
                                )
                                .changed();
                            ui.end_row();
                            ui.label("Survey origin northing");
                            refresh |= ui
                                .add(
                                    egui::DragValue::new(&mut self.datum.survey_origin[1])
                                        .speed(0.1),
                                )
                                .changed();
                            ui.end_row();
                            ui.label("Axes");
                            egui::ComboBox::from_id_salt("terrain_import_axes")
                                .selected_text(match self.datum.axes {
                                    SurveyAxes::EastingNorthing => "Easting / northing (north up)",
                                    SurveyAxes::PlanXy => "Plan X / Y",
                                })
                                .show_ui(ui, |ui| {
                                    refresh |= ui
                                        .selectable_value(
                                            &mut self.datum.axes,
                                            SurveyAxes::EastingNorthing,
                                            "Easting / northing (north up)",
                                        )
                                        .changed();
                                    refresh |= ui
                                        .selectable_value(
                                            &mut self.datum.axes,
                                            SurveyAxes::PlanXy,
                                            "Plan X / Y",
                                        )
                                        .changed();
                                });
                            ui.end_row();
                            let mut rotation = self.datum.rotation.to_degrees();
                            ui.label("Plan rotation");
                            if ui
                                .add(egui::DragValue::new(&mut rotation).speed(0.1).suffix("°"))
                                .changed()
                            {
                                self.datum.rotation = rotation.to_radians();
                                refresh = true;
                            }
                            ui.end_row();
                            ui.label("Vertical datum name");
                            refresh |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.datum.vertical_datum)
                                        .desired_width(300.0),
                                )
                                .changed();
                            ui.end_row();
                            ui.label("Coordinate system");
                            refresh |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.datum.coordinate_system)
                                        .desired_width(300.0),
                                )
                                .changed();
                            ui.end_row();
                        });
                });

                if self.format == SurveyFormat::Dxf {
                    let layers = self
                        .preview
                        .as_ref()
                        .map(|preview| preview.layers.clone())
                        .unwrap_or_default();
                    ui.add_space(6.0);
                    ui.group(|ui| {
                        ui.strong("DXF layers");
                        egui::Grid::new("terrain_import_layers")
                            .num_columns(3)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong("Layer");
                                ui.strong("Entities");
                                ui.strong("Terrain role");
                                ui.end_row();
                                for layer in layers {
                                    ui.label(&layer.name);
                                    ui.label(
                                        layer
                                            .entity_counts
                                            .iter()
                                            .map(|(kind, count)| format!("{kind}: {count}"))
                                            .collect::<Vec<_>>()
                                            .join(", "),
                                    );
                                    let role = self
                                        .settings
                                        .layer_roles
                                        .entry(layer.name.clone())
                                        .or_insert(layer.role);
                                    egui::ComboBox::from_id_salt((
                                        "terrain_import_layer",
                                        &layer.name,
                                    ))
                                    .selected_text(layer_role_label(*role))
                                    .show_ui(ui, |ui| {
                                        for choice in [
                                            LayerRole::Ignore,
                                            LayerRole::Points,
                                            LayerRole::Contours,
                                            LayerRole::Breaklines,
                                            LayerRole::Reference,
                                            LayerRole::SurveyBoundary,
                                        ] {
                                            refresh |= ui
                                                .selectable_value(
                                                    role,
                                                    choice,
                                                    layer_role_label(choice),
                                                )
                                                .changed();
                                        }
                                    });
                                    ui.end_row();
                                }
                            });
                    });
                }

                ui.add_space(6.0);
                ui.group(|ui| {
                    ui.strong("Preview");
                    if let Some(preview) = &self.preview {
                        let stats = &preview.stats;
                        ui.label(format!(
                            "Source bounds: E {:.3}…{:.3}, N {:.3}…{:.3} {}",
                            stats.survey_min[0],
                            stats.survey_max[0],
                            stats.survey_min[1],
                            stats.survey_max[1],
                            self.settings.units.label()
                        ));
                        ui.label(format!(
                            "Elevation: {:.3}…{:.3} m absolute; {:+.3}…{:+.3} m relative",
                            (stats.elevation_min_cm + self.datum.reference_elevation_cm) / 100.0,
                            (stats.elevation_max_cm + self.datum.reference_elevation_cm) / 100.0,
                            stats.elevation_min_cm / 100.0,
                            stats.elevation_max_cm / 100.0
                        ));
                        ui.label(format!(
                            "{} points · {} contours · {} breaklines · {} references · {} excluded",
                            stats.point_count,
                            stats.contour_count,
                            stats.breakline_count,
                            stats.reference_count,
                            stats.excluded_count
                        ));
                        ui.horizontal(|ui| {
                            refresh |= ui
                                .checkbox(
                                    &mut self.simplify,
                                    "Simplify imported contours (original remains stored)",
                                )
                                .changed();
                            ui.add_enabled_ui(self.simplify, |ui| {
                                refresh |= ui
                                    .add(
                                        egui::DragValue::new(&mut self.simplify_tolerance_cm)
                                            .range(0.01..=10_000.0)
                                            .speed(0.5)
                                            .suffix(" cm"),
                                    )
                                    .on_hover_text("Maximum plan deviation")
                                    .changed();
                            });
                        });
                        ui.columns(2, |columns| {
                            columns[0].label("Plan preview");
                            paint_plan_preview(&mut columns[0], preview);
                            columns[1].label("Diagonal terrain profile");
                            paint_profile_preview(&mut columns[1], &self.profile);
                        });
                        if !preview.issues.is_empty() {
                            ui.separator();
                            ui.strong("Import issues");
                            for issue in &preview.issues {
                                let color = if issue.is_error() {
                                    dialog_theme::palette().error_text
                                } else {
                                    dialog_theme::palette().warning_text
                                };
                                ui.colored_label(
                                    color,
                                    format!(
                                        "{}: {}",
                                        if issue.is_error() { "Error" } else { "Warning" },
                                        issue.message
                                    ),
                                );
                            }
                        }
                    }
                    if let Some(error) = &self.error {
                        ui.colored_label(dialog_theme::palette().error_text, error);
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                commit = ui
                    .add_enabled(
                        self.preview.as_ref().is_some_and(|preview| {
                            !preview.issues.iter().any(|issue| issue.is_error())
                        }),
                        egui::Button::new("Import survey"),
                    )
                    .on_hover_text("Adds the source and datum as one undoable edit")
                    .clicked();
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if refresh {
            self.refresh(terrain);
            ctx.request_repaint();
        }
        if commit && let Some((record, source, datum)) = self.import_parts() {
            return TerrainImportOutcome::Import {
                record,
                source,
                datum,
            };
        }
        if open && !cancel {
            TerrainImportOutcome::None
        } else {
            TerrainImportOutcome::Closed
        }
    }
}

fn diagonal_profile(preview: &ImportPreview) -> Vec<[f64; 2]> {
    let mut terrain = Terrain::default();
    terrain.datum = SurveyDatum::default();
    terrain.existing = preview.source.clone();
    let evaluation = sh3d_terrain::evaluate_cached(&terrain);
    let Some(surface) = evaluation.existing.as_ref() else {
        return Vec::new();
    };
    let min = preview.stats.model_min;
    let max = preview.stats.model_max;
    let length = min.distance(max);
    if length <= f64::EPSILON {
        return surface
            .sample(min)
            .map_or_else(Vec::new, |z| vec![[0.0, z]]);
    }
    (0..=64)
        .filter_map(|index| {
            let t = index as f64 / 64.0;
            let point = PlanPoint::new(min.x + (max.x - min.x) * t, min.y + (max.y - min.y) * t);
            surface.sample(point).map(|z| [length * t, z])
        })
        .collect()
}

fn paint_plan_preview(ui: &mut egui::Ui, preview: &ImportPreview) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 180.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 3.0, dialog_theme::palette().viewport_background);
    let min = preview.stats.model_min;
    let max = preview.stats.model_max;
    let sx = (max.x - min.x).abs().max(1.0);
    let sy = (max.y - min.y).abs().max(1.0);
    let scale = ((rect.width() - 12.0) as f64 / sx).min((rect.height() - 12.0) as f64 / sy);
    let map = |point: PlanPoint| {
        Pos2::new(
            rect.left() + 6.0 + ((point.x - min.x) * scale) as f32,
            rect.top() + 6.0 + ((point.y - min.y) * scale) as f32,
        )
    };
    for line in &preview.source.reference_lines {
        for points in line.points.windows(2) {
            ui.painter().line_segment(
                [map(points[0].plan()), map(points[1].plan())],
                Stroke::new(1.0, Color32::from_gray(120)),
            );
        }
    }
    for contour in &preview.source.contours {
        for points in contour.path.points.windows(2) {
            ui.painter().line_segment(
                [map(points[0]), map(points[1])],
                Stroke::new(1.0, Color32::from_rgb(142, 90, 45)),
            );
        }
    }
    for line in &preview.source.breaklines {
        for points in line.points.windows(2) {
            ui.painter().line_segment(
                [map(points[0].plan()), map(points[1].plan())],
                Stroke::new(1.5, Color32::from_rgb(153, 72, 45)),
            );
        }
    }
    for point in preview.source.points.iter().take(8_000) {
        ui.painter().circle_filled(
            map(point.position.plan()),
            1.8,
            Color32::from_rgb(42, 94, 124),
        );
    }
}

fn paint_profile_preview(ui: &mut egui::Ui, profile: &[[f64; 2]]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 180.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 3.0, dialog_theme::palette().viewport_background);
    if profile.len() < 2 {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No continuous surface along the bounds diagonal",
            FontId::proportional(11.0),
            Color32::DARK_GRAY,
        );
        return;
    }
    let x_max = profile.last().map_or(1.0, |point| point[0]).max(1.0);
    let (z_min, z_max) = profile
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), point| {
            (lo.min(point[1]), hi.max(point[1]))
        });
    let z_span = (z_max - z_min).max(1.0);
    let points = profile
        .iter()
        .map(|point| {
            Pos2::new(
                rect.left() + 6.0 + (point[0] / x_max) as f32 * (rect.width() - 12.0),
                rect.bottom() - 6.0 - ((point[1] - z_min) / z_span) as f32 * (rect.height() - 12.0),
            )
        })
        .collect::<Vec<_>>();
    ui.painter().add(egui::Shape::line(
        points,
        Stroke::new(1.5, Color32::from_rgb(58, 112, 73)),
    ));
}

fn format_label(format: SurveyFormat) -> &'static str {
    match format {
        SurveyFormat::Csv => "CSV",
        SurveyFormat::Xyz => "XYZ / text",
        SurveyFormat::Dxf => "ASCII DXF",
    }
}

fn delimiter_label(delimiter: Option<char>) -> &'static str {
    match delimiter {
        None => "Auto",
        Some(',') => "Comma",
        Some(';') => "Semicolon",
        Some('\t') => "Tab",
        Some(' ') => "Whitespace",
        Some(_) => "Custom",
    }
}

fn layer_role_label(role: LayerRole) -> &'static str {
    match role {
        LayerRole::Ignore => "Ignore",
        LayerRole::Points => "Points",
        LayerRole::Contours => "Contours",
        LayerRole::Breaklines => "Breaklines",
        LayerRole::Reference => "Reference linework",
        LayerRole::SurveyBoundary => "Survey boundary",
    }
}
