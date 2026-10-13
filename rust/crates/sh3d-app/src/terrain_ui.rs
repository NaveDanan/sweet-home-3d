use super::*;
use sh3d_app::terrain_workspace::{
    BackgroundTerrainEvaluator, DefaultGradingControlKind as AddControlKind, LinkProfileView,
    TerrainDragOperation, add_default_control_with_limit,
    display_length_unit as terrain_length_unit, place_sketch_point, preview_terrain_drag,
    sketch_point_label, sync_sketch_extent,
};
use sh3d_command::{DrawingSetController, TerrainController};
use sh3d_core::drawing::DrawingSet;
use sh3d_core::terrain::{
    AnalysisOverlay, ElevatedPoint, GradeSurface, GradingControl, GradingKind, LengthUnit,
    PlanPath, PlanPoint, Profile, ProfileInterpolation, ProfileStation, Side, SketchBend,
    SlopeUnit, SurveyAxes, SurveyDatum, Terrain, TerrainDisplay, TerrainTarget, WallCap,
};
use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
use sh3d_render::{
    TerrainPlanHandle, editable_terrain_plan_handles, move_section_marker_handle,
    terrain_legend_items, translate_section_marker,
};
use sh3d_terrain::{
    CutFill, Severity, TerrainEvaluation, cut_fill, format_grade, grade_between, source_hash,
};

use crate::terrain_import_dialog::{TerrainImportDialog, TerrainImportOutcome};

struct TerrainSettingsState {
    datum: SurveyDatum,
    display: TerrainDisplay,
    reference_m: f64,
    move_vertical_cm: f64,
    error: Option<String>,
}

impl TerrainSettingsState {
    fn from_terrain(terrain: &Terrain) -> Self {
        Self {
            datum: terrain.datum.clone(),
            display: terrain.display.clone(),
            reference_m: terrain.datum.reference_elevation_cm / 100.0,
            move_vertical_cm: 0.0,
            error: None,
        }
    }
}

#[derive(Clone)]
enum TerrainDragBefore {
    Terrain(Option<Terrain>),
    Drawings(Option<DrawingSet>),
}

#[derive(Clone)]
struct TerrainPlanDrag {
    source: PrimitiveSource,
    handle_index: Option<usize>,
    press: PlanPoint,
    before: TerrainDragBefore,
    moved: bool,
}

pub(super) struct TerrainUi {
    import_dialog: Option<TerrainImportDialog>,
    settings: Option<TerrainSettingsState>,
    grading_open: bool,
    analysis_open: bool,
    issues_open: bool,
    survey_correction: bool,
    selected_control: Option<ObjectId>,
    control_draft: Option<GradingControl>,
    survey_draft: Option<sh3d_core::terrain::SurveyPoint>,
    inspector_hover: Option<PlanPoint>,
    inspector_pinned: Option<PlanPoint>,
    grade_points: [Option<PlanPoint>; 2],
    cut_fill_cache: Option<(u64, Option<Vec<PlanPoint>>, CutFill)>,
    evaluator: BackgroundTerrainEvaluator,
    plan_drag: Option<TerrainPlanDrag>,
    sketch_open: bool,
    sketch_tab_active: bool,
    sketch_previous_catalog_divider: Option<String>,
    sketch_placing: bool,
    sketch_next_height_cm: f64,
    placement_open: bool,
    placement: TerrainPlacement,
    selected_link: Option<ObjectId>,
    /// Terrain before an in-progress profile-editor drag, for one undo step.
    sketch_gesture_before: Option<Option<Terrain>>,
    error: Option<String>,
}

impl Default for TerrainUi {
    fn default() -> Self {
        Self {
            import_dialog: None,
            settings: None,
            grading_open: false,
            analysis_open: false,
            issues_open: false,
            survey_correction: false,
            selected_control: None,
            control_draft: None,
            survey_draft: None,
            inspector_hover: None,
            inspector_pinned: None,
            grade_points: [None, None],
            cut_fill_cache: None,
            evaluator: BackgroundTerrainEvaluator::default(),
            plan_drag: None,
            sketch_open: false,
            sketch_tab_active: false,
            sketch_previous_catalog_divider: None,
            sketch_placing: false,
            sketch_next_height_cm: 0.0,
            placement_open: false,
            placement: TerrainPlacement::default(),
            selected_link: None,
            sketch_gesture_before: None,
            error: None,
        }
    }
}

impl SweetHome3dApp {
    pub(super) fn terrain_menu_ui(&mut self, ui: &mut egui::Ui) {
        let terrain_exists = self.home.terrain.is_some();
        let site_exists = self.home.site.is_some();
        let active_target = self
            .home
            .terrain
            .as_ref()
            .map(|terrain| terrain.display.active_target);
        let mut define_site = false;
        let mut import = false;
        let mut open_settings = false;
        let mut open_grading = false;
        let mut open_sketch = false;
        let mut open_placement = false;
        let mut open_analysis = false;
        let mut open_issues = false;
        let mut set_target = None;
        let mut rebuild = false;
        let mut remove = false;
        let mut correction = self.terrain_ui.survey_correction;
        ui.menu_button("Site & Terrain", |ui| {
            define_site = ui
                .button(if site_exists {
                    "Edit Site..."
                } else {
                    "Define Site..."
                })
                .clicked();
            import = ui.button("Import Survey (CSV / XYZ / DXF)...").clicked();
            open_sketch = ui
                .add_enabled(
                    site_exists,
                    egui::Button::new("Elevation Points (sketch terrain)..."),
                )
                .on_hover_text(
                    "Shape the ground directly: place points on the plan, set their height \
                     difference to the first (zero) point, and bend the slope between them",
                )
                .on_disabled_hover_text("Define a Site first")
                .clicked();
            open_settings = ui
                .add_enabled(terrain_exists, egui::Button::new("Terrain Settings..."))
                .clicked();
            open_placement = ui
                .add_enabled(site_exists && terrain_exists,
                    egui::Button::new("Place objects on terrain..."))
                .on_hover_text("Place selected furniture, walls, and room floors on the ground")
                .clicked();
            open_grading = ui
                .add_enabled(
                    terrain_exists && site_exists,
                    egui::Button::new("Grading..."),
                )
                .clicked();
            open_analysis = ui
                .add_enabled(
                    terrain_exists && site_exists,
                    egui::Button::new("Analysis..."),
                )
                .clicked();
            open_issues = ui
                .add_enabled(terrain_exists, egui::Button::new("Terrain Issues..."))
                .clicked();
            ui.separator();
            ui.label(RichText::new("Design target").strong());
            for (target, label) in [
                (TerrainTarget::Existing, "Show Existing"),
                (TerrainTarget::Proposed, "Show Proposed"),
            ] {
                if ui
                    .add_enabled(
                        terrain_exists,
                        egui::RadioButton::new(active_target == Some(target), label),
                    )
                    .clicked()
                {
                    set_target = Some(target);
                }
            }
            if ui
                .add_enabled(
                    terrain_exists,
                    egui::Checkbox::new(&mut correction, "Survey correction mode"),
                )
                .on_hover_text(
                    "Deliberate mode: permits Existing survey points and linework to be moved or deleted",
                )
                .changed()
            {
                self.terrain_ui.survey_correction = correction;
            }
            rebuild = ui
                .add_enabled(terrain_exists, egui::Button::new("Rebuild Terrain"))
                .clicked();
            remove = ui
                .add_enabled(terrain_exists, egui::Button::new("Remove Terrain"))
                .clicked();
            ui.separator();
            if ui
                .button("Drawing Set (sections, elevations, sheets)...")
                .on_hover_text("Compose coordinated, scaled drawing sheets and export vector PDF or SVG")
                .clicked()
            {
                self.open_drawing_set_dialog(ui.ctx());
                ui.close();
            }
            if terrain_exists && !site_exists {
                ui.separator();
                ui.colored_label(
                    dialog_theme::palette().warning_text,
                    "Terrain is suspended until a Site is defined.",
                );
            }
            ui.separator();
            ui.label(RichText::new("Surroundings").strong());
            let selected = self.home.environment.surroundings_preset().to_owned();
            for (preset, label) in [
                ("default", "Default"),
                ("authored", "Placed scenery"),
                ("subron", "subron"),
            ] {
                if ui.selectable_label(selected == preset, label).clicked() {
                    if selected != preset {
                        self.select_surroundings(preset);
                    }
                    ui.close();
                }
            }
            if selected == "subron" {
                let area = self.home.environment.surroundings_clear_area();
                if let Some(site) = &self.home.site {
                    ui.label(format!(
                        "Site: {:.2} × {:.2} m",
                        site.width / 100.0,
                        site.depth / 100.0
                    ));
                } else {
                    ui.label(format!(
                        "Clear area: {:.0} × {:.0} m",
                        area[2] / 100.0,
                        area[3] / 100.0
                    ));
                }
                if ui
                    .add_enabled(
                        self.home.site.is_none(),
                        egui::Button::new("Fit around home"),
                    )
                    .on_hover_text(
                        "Recenter the neighborhood and reserve space around the home without scaling the Surroundings",
                    )
                    .clicked()
                {
                    self.select_surroundings("subron");
                    ui.close();
                }
            }
        });
        if let Some(target) = active_target {
            ui.label(
                RichText::new(format!(
                    "Terrain: {}{}",
                    target_label(target),
                    if correction {
                        " · Survey correction"
                    } else {
                        ""
                    }
                ))
                .strong()
                .color({
                    let base = match target {
                        TerrainTarget::Existing => Color32::from_rgb(82, 104, 115),
                        TerrainTarget::Proposed => Color32::from_rgb(135, 79, 38),
                    };
                    if theme::current().is_dark() {
                        theme::mix(base, theme::palette().text, 0.5)
                    } else {
                        base
                    }
                }),
            );
            if self.terrain_ui.evaluator.is_pending() {
                ui.label(
                    RichText::new("Rebuilding terrain…").color(dialog_theme::palette().info_text),
                );
            } else if self.home.terrain.as_ref().is_some_and(|terrain| {
                self.terrain_ui.evaluator.current(terrain).is_none()
                    && self.terrain_ui.evaluator.has_accepted()
            }) {
                ui.label(
                    RichText::new("Terrain changed — Rebuild required")
                        .color(dialog_theme::palette().warning_text),
                );
            }
        }
        if define_site {
            self.begin_site_editor();
            ui.close();
        }
        if import {
            self.begin_terrain_import();
            ui.close();
        }
        if open_settings {
            if let Some(terrain) = &self.home.terrain {
                self.terrain_ui.settings = Some(TerrainSettingsState::from_terrain(terrain));
            }
            ui.close();
        }
        if open_grading {
            self.terrain_ui.grading_open = true;
            ui.close();
        }
        if open_sketch {
            self.open_elevation_sketch();
            ui.close();
        }
        if open_placement {
            let selected = self.home.selected_item_ids();
            self.terrain_ui.placement = self
                .home
                .walls
                .iter()
                .find(|wall| selected.contains(&wall.id))
                .map(|wall| TerrainPlacement::read(&wall.properties))
                .or_else(|| {
                    self.home
                        .rooms
                        .iter()
                        .find(|room| selected.contains(&room.id))
                        .map(|room| TerrainPlacement::read(&room.properties))
                })
                .or_else(|| {
                    fn selected_placement(
                        pieces: &[sh3d_core::HomePieceOfFurniture],
                        selected: &[ObjectId],
                    ) -> Option<TerrainPlacement> {
                        pieces.iter().find_map(|piece| {
                            if selected.contains(&piece.id) {
                                Some(TerrainPlacement::read(&piece.properties))
                            } else {
                                selected_placement(&piece.children, selected)
                            }
                        })
                    }
                    selected_placement(&self.home.furniture, selected)
                })
                .unwrap_or_default();
            self.terrain_ui.placement_open = true;
            ui.close();
        }
        if open_analysis {
            self.terrain_ui.analysis_open = true;
            ui.close();
        }
        if open_issues {
            self.terrain_ui.issues_open = true;
            ui.close();
        }
        if let Some(target) = set_target {
            self.set_terrain_target(target);
            ui.close();
        }
        if rebuild {
            if let Some(terrain) = &self.home.terrain {
                self.terrain_ui.evaluator.request(terrain, true);
                self.status = "Rebuilding terrain…".into();
            }
            ui.close();
        }
        if remove {
            match TerrainController::remove_terrain(&mut self.home, &mut self.undo_history) {
                Ok(()) => self.finish_terrain_change("Terrain removed"),
                Err(error) => self.terrain_ui.error = Some(error),
            }
            ui.close();
        }
    }

    fn show_terrain_placement(&mut self, ctx: &egui::Context) {
        if !self.terrain_ui.placement_open {
            return;
        }
        let selected = self.home.selected_item_ids();
        let walls = self
            .home
            .walls
            .iter()
            .filter(|wall| selected.contains(&wall.id))
            .count();
        let floors = self
            .home
            .rooms
            .iter()
            .filter(|room| selected.contains(&room.id))
            .count();
        fn furniture_count(
            pieces: &[sh3d_core::HomePieceOfFurniture],
            selected: &[ObjectId],
        ) -> usize {
            pieces
                .iter()
                .map(|p| {
                    if selected.contains(&p.id) {
                        1
                    } else {
                        furniture_count(&p.children, selected)
                    }
                })
                .sum()
        }
        let furniture = furniture_count(&self.home.furniture, selected);
        let mut open = true;
        let mut apply = false;
        let (factor, unit) = terrain_length_unit(self.shell.state().unit);
        let mut placement = self.terrain_ui.placement;
        dialog_theme::window("Place Objects on Terrain")
            .id(egui::Id::new("terrain_object_placement"))
            .open(&mut open)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                ui.label(format!("Selected: {furniture} furniture, {walls} wall(s), {floors} floor(s)"));
                ui.label("Select objects in the plan, furniture list, or 3D view.");
                ui.separator();
                ui.radio_value(&mut placement.mode, TerrainPlacementMode::BuildingLevel, "Stay at building level");
                ui.radio_value(&mut placement.mode, TerrainPlacementMode::FollowTerrain, "Follow terrain slope");
                ui.label("Furniture stays upright and its elevation updates. Walls stay vertical; floors follow the slope.");
                ui.horizontal(|ui| {
                    ui.label(format!("Height above {} ({unit})", if placement.mode == TerrainPlacementMode::FollowTerrain { "ground" } else { "level" }));
                    let mut height = f64::from(placement.offset_cm) / factor;
                    if ui.add_sized([88.0, 20.0], egui::DragValue::new(&mut height).speed(0.01).fixed_decimals(2)).changed() {
                        placement.offset_cm = (height * factor) as f32;
                    }
                });
                apply = ui.add_enabled(walls + floors + furniture > 0, egui::Button::new("Apply to selected objects")).clicked();
            });
        self.terrain_ui.placement = placement;
        self.terrain_ui.placement_open = open;
        if apply {
            if placement.mode == TerrainPlacementMode::FollowTerrain
                && self
                    .home
                    .active_terrain()
                    .and_then(|terrain| self.terrain_ui.evaluator.current(terrain))
                    .is_none_or(|evaluation| {
                        evaluation.proposed.is_none() && evaluation.existing.is_none()
                    })
            {
                self.terrain_ui.error =
                    Some("Create a valid terrain surface before placing objects on it.".to_owned());
                return;
            }
            match TerrainController::place_selected_objects(
                &mut self.home,
                &mut self.undo_history,
                placement,
            ) {
                Ok(count) => self.finish_terrain_change(format!(
                    "Updated terrain placement for {count} object(s)"
                )),
                Err(error) => self.terrain_ui.error = Some(error),
            }
        }
    }

    fn begin_terrain_import(&mut self) {
        let Some(path) = dialog_theme::owned_file_dialog()
            .set_title("Import survey")
            .add_filter("Survey data", &["csv", "txt", "xyz", "dxf"])
            .add_filter("CSV / text", &["csv", "txt", "xyz"])
            .add_filter("ASCII DXF", &["dxf"])
            .pick_file()
        else {
            return;
        };
        let datum = self
            .home
            .terrain
            .as_ref()
            .map(|terrain| terrain.datum.clone())
            .unwrap_or_default();
        match TerrainImportDialog::from_path(&path, datum, self.home.terrain.as_ref()) {
            Ok(dialog) => self.terrain_ui.import_dialog = Some(dialog),
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    fn set_terrain_target(&mut self, target: TerrainTarget) {
        let Some(mut display) = self
            .home
            .terrain
            .as_ref()
            .map(|terrain| terrain.display.clone())
        else {
            return;
        };
        display.active_target = target;
        match TerrainController::set_display(&mut self.home, &mut self.undo_history, display) {
            Ok(()) => {
                self.finish_terrain_change(format!("Terrain: {}", target_label(target)));
                self.invalidate_plan_display_cache();
                self.refresh_scene_assets();
            }
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    pub(super) fn sync_terrain_evaluation(&mut self, ctx: &egui::Context) {
        let current_hash = self.home.terrain.as_ref().map(source_hash);
        if let Some(terrain) = &self.home.terrain
            && terrain.display.auto_rebuild
        {
            self.terrain_ui.evaluator.request(terrain, false);
        }
        if self.terrain_ui.evaluator.poll(current_hash) {
            self.invalidate_plan_display_cache();
            self.refresh_terrain_geometry();
        }
        if self.terrain_ui.evaluator.is_pending() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    pub(super) fn terrain_presentation_home(&self) -> Option<Home> {
        let terrain = self.home.terrain.as_ref()?;
        if self.terrain_ui.evaluator.current(terrain).is_some() {
            return None;
        }
        let mut home = self.home.clone();
        home.terrain = self
            .terrain_ui
            .evaluator
            .accepted_terrain()
            .cloned()
            .map(|mut built| {
                built.enabled = terrain.enabled;
                let built_tolerance = built.display.geometry_tolerance_cm;
                built.display = terrain.display.clone();
                built.display.geometry_tolerance_cm = built_tolerance;
                built
            });
        Some(home)
    }

    pub(super) fn show_terrain_workspace(&mut self, ctx: &egui::Context) {
        self.show_terrain_import(ctx);
        self.show_terrain_settings(ctx);
        self.show_survey_correction_panel(ctx);
        self.show_grading_panel(ctx);
        self.show_terrain_placement(ctx);
        self.show_terrain_analysis(ctx);
        self.show_terrain_issues(ctx);
        self.show_terrain_error_banner(ctx);
        if let Some(error) = self.terrain_ui.error.clone() {
            let mut open = true;
            dialog_theme::window("Terrain message")
                .id(egui::Id::new("terrain_error_message"))
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    dialog_theme::apply(ui);
                    ui.colored_label(dialog_theme::palette().error_text, error);
                    if ui.button("OK").clicked() {
                        self.terrain_ui.error = None;
                    }
                });
            if !open {
                self.terrain_ui.error = None;
            }
        }
    }

    fn show_terrain_import(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.terrain_ui.import_dialog.take() else {
            return;
        };
        match dialog.show(ctx, self.home.terrain.as_ref()) {
            TerrainImportOutcome::None => self.terrain_ui.import_dialog = Some(dialog),
            TerrainImportOutcome::Closed => {}
            TerrainImportOutcome::Import {
                record,
                source,
                datum,
            } => match TerrainController::import_survey(
                &mut self.home,
                &mut self.undo_history,
                record,
                source,
                Some(datum),
            ) {
                Ok(()) => {
                    self.finish_terrain_change("Survey imported");
                    if let Some(terrain) = &self.home.terrain {
                        self.terrain_ui.evaluator.request(terrain, true);
                    }
                }
                Err(error) => {
                    self.terrain_ui.error = Some(error);
                    self.terrain_ui.import_dialog = Some(dialog);
                }
            },
        }
    }

    fn show_terrain_settings(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.terrain_ui.settings.take() else {
            return;
        };
        let Some(terrain) = self.home.terrain.as_ref() else {
            return;
        };
        let original_reference = terrain.datum.reference_elevation_cm;
        let mut open = true;
        let mut relabel = false;
        let mut move_vertical = false;
        let mut keep_survey = false;
        let mut apply_metadata = false;
        let mut apply_display = false;
        dialog_theme::window("Terrain Settings")
            .id(egui::Id::new("terrain_settings_dialog"))
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(650.0, 720.0))
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Datum");
                    ui.label("These three elevation operations are intentionally different.");
                    ui.group(|ui| {
                        egui::Grid::new("terrain_reference_ops")
                            .num_columns(2)
                            .spacing([12.0, 7.0])
                            .show(ui, |ui| {
                                ui.label("New building-zero elevation");
                                ui.add(
                                    egui::DragValue::new(&mut state.reference_m)
                                        .speed(0.01)
                                        .suffix(" m absolute"),
                                );
                                ui.end_row();
                                ui.label("Vertical movement");
                                let (factor, unit) = terrain_length_unit(self.shell.state().unit);
                                let mut delta = state.move_vertical_cm / factor;
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut delta)
                                            .speed(1.0 / factor)
                                            .suffix(format!(" {unit}")),
                                    )
                                    .changed()
                                {
                                    state.move_vertical_cm = delta * factor;
                                }

                                ui.end_row();
                            });
                        if ui.button("Relabel datum (labels only)").clicked() {
                            relabel = true;
                        }
                        if ui.button("Move terrain vertically").clicked() {
                            move_vertical = true;
                        }
                        if ui
                            .button("Set building reference, keep survey elevations")
                            .clicked()
                        {
                            keep_survey = true;
                        }
                    });
                    ui.group(|ui| {
                        ui.strong("Datum metadata (does not move terrain)");
                        egui::Grid::new("terrain_datum_metadata")
                            .num_columns(2)
                            .show(ui, |ui| {
                                ui.label("Vertical datum");
                                ui.text_edit_singleline(&mut state.datum.vertical_datum);
                                ui.end_row();
                                ui.label("Coordinate system");
                                ui.text_edit_singleline(&mut state.datum.coordinate_system);
                                ui.end_row();
                                ui.label("Survey units");
                                egui::ComboBox::from_id_salt("terrain_datum_units")
                                    .selected_text(state.datum.survey_units.label())
                                    .show_ui(ui, |ui| {
                                        for unit in LengthUnit::ALL {
                                            ui.selectable_value(
                                                &mut state.datum.survey_units,
                                                unit,
                                                unit.label(),
                                            );
                                        }
                                    });
                                ui.end_row();
                                ui.label("Survey origin E");
                                ui.add(egui::DragValue::new(&mut state.datum.survey_origin[0]));
                                ui.end_row();
                                ui.label("Survey origin N");
                                ui.add(egui::DragValue::new(&mut state.datum.survey_origin[1]));
                                ui.end_row();
                                ui.label("Axes");
                                egui::ComboBox::from_id_salt("terrain_datum_axes")
                                    .selected_text(match state.datum.axes {
                                        SurveyAxes::EastingNorthing => "Easting / northing",
                                        SurveyAxes::PlanXy => "Plan X / Y",
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut state.datum.axes,
                                            SurveyAxes::EastingNorthing,
                                            "Easting / northing",
                                        );
                                        ui.selectable_value(
                                            &mut state.datum.axes,
                                            SurveyAxes::PlanXy,
                                            "Plan X / Y",
                                        );
                                    });
                                ui.end_row();
                                let mut rotation = state.datum.rotation.to_degrees();
                                ui.label("Rotation");
                                if ui
                                    .add(egui::DragValue::new(&mut rotation).speed(0.1).suffix("°"))
                                    .changed()
                                {
                                    state.datum.rotation = rotation.to_radians();
                                }
                                ui.end_row();
                            });
                        apply_metadata = ui.button("Apply datum metadata").clicked();
                    });

                    ui.separator();
                    ui.heading("Display and visibility");
                    egui::Grid::new("terrain_display_flags")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for (label, value) in [
                                ("Show terrain in 3D", &mut state.display.visible_3d),
                                ("Survey sources", &mut state.display.show_survey),
                                (
                                    "Existing contours",
                                    &mut state.display.show_existing_contours,
                                ),
                                (
                                    "Proposed contours",
                                    &mut state.display.show_proposed_contours,
                                ),
                                ("Spot elevations", &mut state.display.show_spot_elevations),
                                ("Grade arrows", &mut state.display.show_grade_arrows),
                                ("Grade limits", &mut state.display.show_grade_limits),
                                ("Retaining walls", &mut state.display.show_retaining_walls),
                                ("Foundation walls", &mut state.display.show_foundations),
                                ("Driveways / paths", &mut state.display.show_paths),
                                ("No-data areas", &mut state.display.show_no_data),
                                ("Smooth shading", &mut state.display.smooth_shading),
                                ("Automatic rebuild", &mut state.display.auto_rebuild),
                                ("Hide Surroundings", &mut state.display.hide_surroundings),
                                ("Terrain edge skirt", &mut state.display.edge_skirt),
                            ] {
                                ui.label("");
                                ui.checkbox(value, label);
                                ui.end_row();
                            }
                            ui.label("Analysis overlay");
                            egui::ComboBox::from_id_salt("terrain_overlay")
                                .selected_text(overlay_label(state.display.overlay))
                                .show_ui(ui, |ui| {
                                    for overlay in [
                                        AnalysisOverlay::None,
                                        AnalysisOverlay::Slope,
                                        AnalysisOverlay::Elevation,
                                        AnalysisOverlay::Flow,
                                        AnalysisOverlay::CutFill,
                                    ] {
                                        ui.selectable_value(
                                            &mut state.display.overlay,
                                            overlay,
                                            overlay_label(overlay),
                                        );
                                    }
                                });
                            ui.end_row();
                            let (factor, unit) = terrain_length_unit(self.shell.state().unit);
                            let mut contour = state.display.contour_interval_cm / factor;
                            ui.label("Contour interval");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut contour)
                                        .range(0.001..=1_000_000.0)
                                        .suffix(format!(" {unit}")),
                                )
                                .changed()
                            {
                                state.display.contour_interval_cm = contour * factor;
                            }
                            ui.end_row();
                            ui.label("Major contour every");
                            ui.add(
                                egui::DragValue::new(&mut state.display.major_contour_every)
                                    .range(1..=100),
                            );
                            ui.end_row();
                            let mut tolerance = state.display.geometry_tolerance_cm / factor;
                            ui.label("Geometry tolerance");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut tolerance)
                                        .range(0.001..=100_000.0)
                                        .suffix(format!(" {unit}")),
                                )
                                .changed()
                            {
                                state.display.geometry_tolerance_cm = tolerance * factor;
                            }
                            ui.end_row();
                            ui.label("Slope units");
                            egui::ComboBox::from_id_salt("terrain_slope_unit")
                                .selected_text(slope_unit_label(state.display.slope_unit))
                                .show_ui(ui, |ui| {
                                    for unit in [
                                        SlopeUnit::Percent,
                                        SlopeUnit::Degrees,
                                        SlopeUnit::RiseToRun,
                                    ] {
                                        ui.selectable_value(
                                            &mut state.display.slope_unit,
                                            unit,
                                            slope_unit_label(unit),
                                        );
                                    }
                                });
                            ui.end_row();
                            ui.label("Slope bands");
                            ui.vertical(|ui| {
                                let mut remove = None;
                                let can_remove = state.display.slope_bands_percent.len() > 1;
                                ui.horizontal_wrapped(|ui| {
                                    for (index, limit) in
                                        state.display.slope_bands_percent.iter_mut().enumerate()
                                    {
                                        ui.add(
                                            egui::DragValue::new(limit)
                                                .range(0.0..=10_000.0)
                                                .speed(0.5)
                                                .suffix("%"),
                                        )
                                        .on_hover_text(
                                            format!("Upper limit for slope band {}", index + 1),
                                        );
                                        if can_remove && ui.small_button("−").clicked() {
                                            remove = Some(index);
                                        }
                                    }
                                    if ui.button("+ Band").clicked() {
                                        let next = state
                                            .display
                                            .slope_bands_percent
                                            .last()
                                            .copied()
                                            .unwrap_or(0.0)
                                            + 5.0;
                                        state.display.slope_bands_percent.push(next);
                                    }
                                });
                                if let Some(index) = remove {
                                    state.display.slope_bands_percent.remove(index);
                                }
                                state.display.slope_bands_percent.sort_by(f64::total_cmp);
                                state
                                    .display
                                    .slope_bands_percent
                                    .dedup_by(|left, right| *left == *right);
                            });
                            ui.end_row();
                            ui.label("Elevation bands");
                            ui.horizontal(|ui| {
                                let mut automatic =
                                    state.display.elevation_band_interval_cm.is_none();
                                if ui.checkbox(&mut automatic, "Auto (five bands)").changed() {
                                    state.display.elevation_band_interval_cm = (!automatic)
                                        .then_some(
                                            state.display.contour_interval_cm.max(f64::EPSILON),
                                        );
                                }
                                if let Some(interval_cm) =
                                    state.display.elevation_band_interval_cm.as_mut()
                                {
                                    let mut interval = *interval_cm / factor;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut interval)
                                                .range(0.001..=1_000_000.0)
                                                .speed(0.1)
                                                .suffix(format!(" {unit}")),
                                        )
                                        .on_hover_text("Fixed elevation overlay band interval")
                                        .changed()
                                    {
                                        *interval_cm = interval * factor;
                                    }
                                }
                            });
                            ui.end_row();
                        });
                    if state.display.overlay != AnalysisOverlay::None {
                        let mut legend_terrain = terrain.clone();
                        legend_terrain.display = state.display.clone();
                        ui.group(|ui| {
                            ui.strong("Legend");
                            if self.terrain_ui.evaluator.current(terrain).is_some() {
                                for item in
                                    terrain_legend_items(&legend_terrain, self.plan_unit_system())
                                {
                                    let rgba = item.color.0;
                                    let color = Color32::from_rgba_unmultiplied(
                                        (rgba >> 16) as u8,
                                        (rgba >> 8) as u8,
                                        rgba as u8,
                                        (rgba >> 24) as u8,
                                    );
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui
                                            .allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                        ui.painter().rect_filled(rect, 1.0, color);
                                        ui.label(item.label);
                                    });
                                }
                            } else {
                                ui.label("Rebuild terrain to refresh this legend.");
                            }
                        });
                    }
                    if let Some(error) = &state.error {
                        ui.colored_label(dialog_theme::palette().error_text, error);
                    }
                    apply_display = ui.button("Apply display settings").clicked();
                });
            });

        let result = if relabel {
            TerrainController::relabel_datum(
                &mut self.home,
                &mut self.undo_history,
                state.reference_m * 100.0,
            )
        } else if move_vertical {
            TerrainController::move_terrain_vertically(
                &mut self.home,
                &mut self.undo_history,
                state.move_vertical_cm,
            )
        } else if keep_survey {
            TerrainController::set_building_reference_keep_survey(
                &mut self.home,
                &mut self.undo_history,
                state.reference_m * 100.0,
            )
        } else if apply_metadata {
            state.datum.reference_elevation_cm = original_reference;
            TerrainController::set_datum_metadata(
                &mut self.home,
                &mut self.undo_history,
                state.datum.clone(),
            )
        } else if apply_display {
            TerrainController::set_display(
                &mut self.home,
                &mut self.undo_history,
                state.display.clone(),
            )
        } else {
            Ok(())
        };
        if relabel || move_vertical || keep_survey || apply_metadata || apply_display {
            match result {
                Ok(()) => {
                    self.finish_terrain_change("Terrain settings updated");
                    if apply_display {
                        self.invalidate_plan_display_cache();
                        self.refresh_scene_assets();
                    }
                    if let Some(terrain) = &self.home.terrain {
                        state.datum = terrain.datum.clone();
                        state.display = terrain.display.clone();
                        state.reference_m = terrain.datum.reference_elevation_cm / 100.0;
                        self.terrain_ui.evaluator.request(terrain, false);
                    }
                    state.move_vertical_cm = 0.0;
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
        }
        if open {
            self.terrain_ui.settings = Some(state);
        }
    }

    fn show_survey_correction_panel(&mut self, ctx: &egui::Context) {
        if !self.terrain_ui.survey_correction {
            self.terrain_ui.survey_draft = None;
            return;
        }
        let Some(terrain) = self.home.terrain.as_ref() else {
            return;
        };
        let selected_id = self.home.selected_item_ids().first();
        if self
            .terrain_ui
            .survey_draft
            .as_ref()
            .is_none_or(|draft| Some(&draft.id) != selected_id)
        {
            self.terrain_ui.survey_draft = selected_id.and_then(|id| {
                terrain
                    .existing
                    .points
                    .iter()
                    .find(|point| &point.id == id)
                    .cloned()
            });
        }
        let mut open = true;
        let mut apply = false;
        let mut remove = false;
        dialog_theme::window("Survey Corrections")
            .id(egui::Id::new("terrain_survey_corrections"))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                ui.colored_label(
                    dialog_theme::palette().warning_text,
                    "Existing survey correction mode is active.",
                );
                ui.label(
                    "Select a survey point in the plan, then drag it or enter corrected values.",
                );
                if let Some(draft) = self.terrain_ui.survey_draft.as_mut() {
                    let (factor, unit) = terrain_length_unit(self.shell.state().unit);
                    egui::Grid::new("survey_correction_values")
                        .num_columns(2)
                        .spacing([12.0, 7.0])
                        .show(ui, |ui| {
                            ui.label("Point");
                            ui.label(draft.id.as_str());
                            ui.end_row();
                            let mut x = draft.position.x / factor;
                            ui.label("Plan X");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut x)
                                        .speed(0.1)
                                        .suffix(format!(" {unit}")),
                                )
                                .changed()
                            {
                                draft.position.x = x * factor;
                            }
                            ui.end_row();
                            let mut y = draft.position.y / factor;
                            ui.label("Plan Y");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut y)
                                        .speed(0.1)
                                        .suffix(format!(" {unit}")),
                                )
                                .changed()
                            {
                                draft.position.y = y * factor;
                            }
                            ui.end_row();
                            let mut z = draft.position.z / factor;
                            ui.label("Relative elevation");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut z)
                                        .speed(0.1)
                                        .suffix(format!(" {unit}")),
                                )
                                .changed()
                            {
                                draft.position.z = z * factor;
                            }
                            ui.end_row();
                            let mut absolute_m =
                                (draft.position.z + terrain.datum.reference_elevation_cm) / 100.0;
                            ui.label("Absolute elevation");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut absolute_m)
                                        .speed(0.01)
                                        .suffix(" m"),
                                )
                                .changed()
                            {
                                draft.position.z =
                                    absolute_m * 100.0 - terrain.datum.reference_elevation_cm;
                            }
                            ui.end_row();
                            ui.label("Point code");
                            ui.text_edit_singleline(&mut draft.code);
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut draft.enabled, "Use point in Existing terrain");
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        apply = ui.button("Apply correction").clicked();
                        remove = ui.button("Delete survey point").clicked();
                    });
                } else {
                    ui.label("No survey point is selected.");
                }
            });
        if apply && let Some(draft) = self.terrain_ui.survey_draft.clone() {
            let mut updated = terrain.clone();
            if let Some(point) = updated
                .existing
                .points
                .iter_mut()
                .find(|point| point.id == draft.id)
            {
                *point = draft;
            }
            match TerrainController::apply(
                &mut self.home,
                &mut self.undo_history,
                Some(updated),
                "Correct Survey",
            ) {
                Ok(()) => self.finish_terrain_change("Survey point corrected"),
                Err(error) => self.terrain_ui.error = Some(error),
            }
        }
        if remove && let Some(draft) = self.terrain_ui.survey_draft.take() {
            match TerrainController::remove_survey_objects(
                &mut self.home,
                &mut self.undo_history,
                &[draft.id],
            ) {
                Ok(()) => {
                    self.home.set_selected_items(Vec::new());
                    self.finish_terrain_change("Survey point deleted");
                }
                Err(error) => self.terrain_ui.error = Some(error),
            }
        }
        if !open {
            self.terrain_ui.survey_correction = false;
            self.terrain_ui.survey_draft = None;
        }
    }

    fn show_grading_panel(&mut self, ctx: &egui::Context) {
        if !self.terrain_ui.grading_open {
            return;
        }
        let Some(terrain) = self.home.terrain.clone() else {
            self.terrain_ui.grading_open = false;
            return;
        };
        let mut open = true;
        let mut add = None;
        let mut select = None;
        let mut toggle = None;
        let mut delete = false;
        let mut duplicate = false;
        let mut apply = false;
        let evaluation = self.terrain_ui.evaluator.current(&terrain);
        dialog_theme::window("Grading")
            .id(egui::Id::new("terrain_grading_panel"))
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(620.0, 700.0))
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                ui.label("Proposed controls. Each Apply, duplicate, delete, or enable change is one undo step.");
                ui.horizontal_wrapped(|ui| {
                    for (kind, label) in AddControlKind::ALL {
                        if ui.button(format!("+ {label}")).clicked() {
                            add = Some(kind);
                        }
                    }
                });
                ui.separator();
                ui.columns(2, |columns| {
                    columns[0].set_min_width(210.0);
                    columns[0].strong("Controls");
                    egui::ScrollArea::vertical()
                        .max_height(520.0)
                        .show(&mut columns[0], |ui| {
                            for control in &terrain.grading {
                                ui.horizontal(|ui| {
                                    let mut enabled = control.enabled;
                                    if ui
                                        .checkbox(&mut enabled, "Enabled")
                                        .on_hover_text(if enabled { "Enabled" } else { "Disabled" })
                                        .changed()
                                    {
                                        toggle = Some((control.id.clone(), enabled));
                                    }
                                    let selected = self.terrain_ui.selected_control.as_ref()
                                        == Some(&control.id);
                                    if ui
                                        .selectable_label(
                                            selected,
                                            format!(
                                                "{} · {}",
                                                control.display_name(),
                                                control.kind.label()
                                            ),
                                        )
                                        .clicked()
                                    {
                                        select = Some(control.id.clone());
                                    }
                                    if let Some(evaluation) = &evaluation {
                                        let count = evaluation
                                            .issues
                                            .iter()
                                            .filter(|issue| issue.objects.contains(&control.id))
                                            .count();
                                        if count > 0 {
                                            ui.colored_label(
                                                dialog_theme::palette().error_text,
                                                format!("⚠ {count}"),
                                            );
                                        }
                                    }
                                });
                            }
                        });
                    columns[1].strong("Properties");
                    if let Some(draft) = self.terrain_ui.control_draft.as_mut() {
                        let (factor, unit) = terrain_length_unit(self.shell.state().unit);
                        edit_grading_control(
                            &mut columns[1],
                            draft,
                            factor,
                            unit,
                            terrain.datum.reference_elevation_cm,
                        );
                        if let Some(evaluation) = &evaluation {
                            show_control_derived(
                                &mut columns[1],
                                draft,
                                evaluation,
                                terrain.display.slope_unit,
                                terrain.datum.reference_elevation_cm,
                            );
                        }
                        columns[1].horizontal(|ui| {
                            apply = ui.button("Apply").clicked();
                            duplicate = ui.button("Duplicate").clicked();
                            delete = ui.button("Delete").clicked();
                        });
                    } else {
                        columns[1].label("Select a control to edit its geometry and elevations.");
                    }
                });
            });
        if let Some(id) = select {
            self.terrain_ui.selected_control = Some(id.clone());
            self.terrain_ui.control_draft = terrain.control(&id).cloned();
            self.home.set_selected_items(vec![id]);
        }
        if let Some((id, enabled)) = toggle {
            match TerrainController::set_control_enabled(
                &mut self.home,
                &mut self.undo_history,
                &id,
                enabled,
            ) {
                Ok(()) => {
                    if self.terrain_ui.selected_control.as_ref() == Some(&id)
                        && let Some(draft) = self.terrain_ui.control_draft.as_mut()
                    {
                        draft.enabled = enabled;
                    }
                    self.finish_terrain_change(if enabled {
                        "Grading control enabled"
                    } else {
                        "Grading control disabled"
                    });
                }
                Err(error) => self.terrain_ui.error = Some(error),
            }
        }
        if let Some(kind) = add {
            self.add_default_grading_control(kind);
        }
        if apply {
            if let Some(draft) = self.terrain_ui.control_draft.clone() {
                match TerrainController::update_control(
                    &mut self.home,
                    &mut self.undo_history,
                    draft,
                ) {
                    Ok(()) => self.finish_terrain_change("Grading control updated"),
                    Err(error) => self.terrain_ui.error = Some(error),
                }
            }
        }
        if duplicate {
            if let Some(mut draft) = self.terrain_ui.control_draft.clone() {
                draft.id = ObjectId::generated("grading");
                draft.name = if draft.name.is_empty() {
                    format!("{} copy", draft.kind.label())
                } else {
                    format!("{} copy", draft.name)
                };
                match TerrainController::add_control(
                    &mut self.home,
                    &mut self.undo_history,
                    draft.clone(),
                ) {
                    Ok(()) => {
                        self.terrain_ui.selected_control = Some(draft.id.clone());
                        self.terrain_ui.control_draft = Some(draft);
                        self.finish_terrain_change("Grading control duplicated");
                    }
                    Err(error) => self.terrain_ui.error = Some(error),
                }
            }
        }
        if delete {
            if let Some(id) = self.terrain_ui.selected_control.clone() {
                match TerrainController::remove_control(&mut self.home, &mut self.undo_history, &id)
                {
                    Ok(()) => {
                        self.terrain_ui.selected_control = None;
                        self.terrain_ui.control_draft = None;
                        self.finish_terrain_change("Grading control deleted");
                    }
                    Err(error) => self.terrain_ui.error = Some(error),
                }
            }
        }
        self.terrain_ui.grading_open = open;
    }

    fn add_default_grading_control(&mut self, kind: AddControlKind) {
        let Some(mut terrain) = self.home.terrain.clone() else {
            return;
        };
        let center = self.default_grading_center(kind);
        let elevation = self
            .terrain_ui
            .evaluator
            .current(&terrain)
            .as_ref()
            .and_then(|evaluation| {
                evaluation
                    .proposed
                    .as_ref()
                    .or(evaluation.existing.as_ref())
            })
            .and_then(|surface| surface.sample(center))
            .unwrap_or(0.0);
        let control = add_default_control_with_limit(&mut terrain, kind, center, elevation);
        let id = control.id.clone();
        match TerrainController::apply(
            &mut self.home,
            &mut self.undo_history,
            Some(terrain),
            &format!("Add {}", control.kind.label()),
        ) {
            Ok(()) => {
                self.terrain_ui.selected_control = Some(id.clone());
                self.terrain_ui.control_draft = self
                    .home
                    .terrain
                    .as_ref()
                    .and_then(|terrain| terrain.control(&id))
                    .cloned();
                self.home.set_selected_items(vec![id]);
                self.finish_terrain_change(format!("{} added", control.kind.label()));
            }
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    fn default_grading_center(&self, kind: AddControlKind) -> PlanPoint {
        if matches!(kind, AddControlKind::FlatPad | AddControlKind::SlopedPad) {
            let selected = self.home.selected_item_ids();
            let points = self
                .home
                .rooms
                .iter()
                .filter(|room| selected.contains(&room.id))
                .flat_map(|room| room.points.iter().copied())
                .collect::<Vec<_>>();
            if !points.is_empty() {
                let sum = points
                    .iter()
                    .copied()
                    .fold(glam::Vec2::ZERO, |sum, point| sum + point);
                let center = sum / points.len() as f32;
                return PlanPoint::new(center.x as f64, center.y as f64);
            }
        }
        if let Some(site) = &self.home.site {
            PlanPoint::new(site.x as f64, site.y as f64)
        } else if let Some((min, max)) = self.home_plan_bounds() {
            let center = (min + max) * 0.5;
            PlanPoint::new(center.x as f64, center.y as f64)
        } else {
            PlanPoint::default()
        }
    }

    fn show_terrain_analysis(&mut self, ctx: &egui::Context) {
        if !self.terrain_ui.analysis_open {
            return;
        }
        let Some(terrain) = self.home.terrain.as_ref() else {
            self.terrain_ui.analysis_open = false;
            return;
        };
        let evaluation = self.terrain_ui.evaluator.current(terrain);
        let analysis_region = terrain.analysis.region.clone();
        let cut_fill_report = evaluation.as_ref().and_then(|evaluation| {
            let existing = evaluation.existing.as_ref()?;
            let proposed = evaluation.proposed.as_ref()?;
            let region = analysis_region
                .as_ref()
                .map(|ring| vec![ring.clone()])
                .unwrap_or_else(|| evaluation.disturbed.clone());
            if region.is_empty() {
                return None;
            }
            if let Some((hash, cached_region, report)) = self.terrain_ui.cut_fill_cache.as_ref()
                && *hash == evaluation.source_hash
                && cached_region == &analysis_region
            {
                return Some(*report);
            }
            let report = cut_fill(existing, proposed, &region);
            self.terrain_ui.cut_fill_cache =
                Some((evaluation.source_hash, analysis_region.clone(), report));
            Some(report)
        });
        let mut open = true;
        dialog_theme::window("Terrain Analysis")
            .id(egui::Id::new("terrain_analysis_window"))
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(540.0, 650.0))
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                if self.terrain_ui.evaluator.is_pending() {
                    ui.colored_label(dialog_theme::palette().info_text, "Rebuilding terrain…");
                }
                let point = self
                    .terrain_ui
                    .inspector_pinned
                    .or(self.terrain_ui.inspector_hover);
                ui.heading("Height inspector");
                ui.label("Move over the plan to inspect; click the plan to pin a location.");
                if let (Some(point), Some(evaluation)) = (point, evaluation.as_ref()) {
                    ui.label(format!("Plan X {:.2} m, Y {:.2} m", point.x / 100.0, point.y / 100.0));
                    for (label, surface) in [
                        ("Existing", evaluation.existing.as_ref()),
                        ("Proposed", evaluation.proposed.as_ref()),
                    ] {
                        if let Some(surface) = surface {
                            if let Some(z) = surface.sample(point) {
                                let absolute = z + terrain.datum.reference_elevation_cm;
                                let slope = surface.slope(point);
                                ui.label(format!(
                                    "{label}: {absolute:.1} cm absolute · {z:+.1} cm relative · slope {}",
                                    slope
                                        .map(|slope| {
                                            if slope.flat {
                                                "flat".to_owned()
                                            } else {
                                                format_grade(
                                                    Some(slope.grade),
                                                    terrain.display.slope_unit,
                                                )
                                            }
                                        })
                                        .unwrap_or_else(|| "undefined".into())
                                ));
                            } else {
                                ui.label(format!("{label}: no data"));
                            }
                        } else {
                            ui.label(format!("{label}: unavailable"));
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Use as grade point A").clicked() {
                            self.terrain_ui.grade_points[0] = Some(point);
                        }
                        if ui.button("Use as grade point B").clicked() {
                            self.terrain_ui.grade_points[1] = Some(point);
                        }
                        if ui.button("Unpin").clicked() {
                            self.terrain_ui.inspector_pinned = None;
                        }
                    });
                } else {
                    ui.label("No terrain height at the current pointer.");
                }
                ui.separator();
                ui.heading("Grade between two points");
                if let (Some(a), Some(b), Some(evaluation)) = (
                    self.terrain_ui.grade_points[0],
                    self.terrain_ui.grade_points[1],
                    evaluation.as_ref(),
                ) {
                    let surface = evaluation.surface(terrain.display.active_target);
                    if let Some((za, zb)) =
                        surface.and_then(|surface| surface.sample(a).zip(surface.sample(b)))
                    {
                        let grade = grade_between(
                            ElevatedPoint::new(a.x, a.y, za),
                            ElevatedPoint::new(b.x, b.y, zb),
                        );
                        ui.label(format!("Rise: {:+.3} m", grade.rise / 100.0));
                        ui.label(format!("Horizontal run: {:.3} m", grade.run / 100.0));
                        ui.label(match grade.grade {
                            Some(value) => format!(
                                "Grade: {}",
                                format_grade(Some(value), terrain.display.slope_unit)
                            ),
                            None => "Grade: vertical (undefined grade)".into(),
                        });
                    } else {
                        ui.label("Both points must lie on the active surface.");
                    }
                } else {
                    ui.label("Choose A and B from the height inspector.");
                }
                ui.separator();
                ui.heading("Driveway and path grades");
                if let Some(evaluation) = evaluation.as_ref() {
                    for path in &evaluation.paths {
                        let name = terrain
                            .control(&path.id)
                            .map(GradingControl::display_name)
                            .unwrap_or_else(|| path.id.as_str().to_owned());
                        ui.label(format!(
                            "{name}: average {}",
                            format_grade(path.average_grade(), terrain.display.slope_unit)
                        ));
                        ui.label(format!(
                            "Local: {}",
                            path.local_grades()
                                .into_iter()
                                .map(|grade| format_grade(grade, terrain.display.slope_unit))
                                .collect::<Vec<_>>()
                                .join(" · ")
                        ));
                        if let (Some(first), Some(last)) =
                            (path.center_z.first(), path.center_z.last())
                        {
                            ui.label(format!(
                                "Entry levels: {:+.3} m / {:+.3} m relative",
                                first / 100.0,
                                last / 100.0
                            ));
                        }
                    }
                }
                ui.separator();
                ui.heading("Cut / Fill report");
                if let Some(report) = cut_fill_report {
                    ui.label("Surfaces compared: Existing and Proposed");
                    ui.label(format!("Cut: {:.3} m³", report.cut_m3));
                    ui.label(format!("Fill: {:.3} m³", report.fill_m3));
                    ui.label(format!(
                        "{}: {:+.3} m³",
                        if report.net_m3() >= 0.0 {
                            "Net excavation"
                        } else {
                            "Net fill"
                        },
                        report.net_m3()
                    ));
                    ui.label(format!(
                        "Total movement: {:.3} m³",
                        report.total_movement_m3()
                    ));
                    ui.label(format!("Compared area: {:.3} m²", report.compared_area_m2));
                    ui.label(format!(
                        "Excluded no-data area: {:.3} m²",
                        report.excluded_area_m2
                    ));
                    ui.weak("Geometric estimate; no soil expansion or compaction factors");
                } else if evaluation.as_ref().is_some_and(|evaluation| {
                    evaluation.existing.is_some()
                        && evaluation.proposed.is_some()
                        && terrain.analysis.region.is_none()
                        && evaluation.disturbed.is_empty()
                }) {
                    ui.label("Add a grade limit or define an analysis region.");
                } else {
                    ui.label("Both current surfaces are required.");
                }
            });
        self.terrain_ui.analysis_open = open;
    }

    fn show_terrain_issues(&mut self, ctx: &egui::Context) {
        if !self.terrain_ui.issues_open {
            return;
        }
        let Some(terrain) = self.home.terrain.as_ref() else {
            self.terrain_ui.issues_open = false;
            return;
        };
        let mut open = true;
        let issues = self
            .terrain_ui
            .evaluator
            .current(terrain)
            .as_ref()
            .map(|evaluation| evaluation.issues.clone())
            .unwrap_or_default();
        let mut selected = None;
        dialog_theme::window("Terrain Issues")
            .id(egui::Id::new("terrain_issues_window"))
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(560.0, 420.0))
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                if issues.is_empty() {
                    ui.label("No terrain issues in the current evaluation.");
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for issue in &issues {
                        let icon = match issue.severity {
                            Severity::Error => "⛔",
                            Severity::Warning => "⚠",
                        };
                        if ui
                            .button(format!("{icon} {}", issue.message))
                            .on_hover_text(format!(
                                "Objects: {}",
                                issue
                                    .objects
                                    .iter()
                                    .map(ObjectId::as_str)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ))
                            .clicked()
                        {
                            selected = Some((issue.objects.clone(), issue.location));
                        }
                    }
                });
            });
        if let Some((objects, location)) = selected {
            self.home.set_selected_items(objects);
            if let Some(location) = location {
                self.center_plan_on_terrain_point(location);
            } else {
                self.pending_show_selection = true;
            }
        }
        self.terrain_ui.issues_open = open;
    }

    fn show_terrain_error_banner(&mut self, ctx: &egui::Context) {
        let has_errors = self.home.terrain.as_ref().is_some_and(|terrain| {
            self.terrain_ui
                .evaluator
                .current(terrain)
                .is_some_and(|evaluation| evaluation.has_errors())
        });
        if !has_errors {
            return;
        }
        egui::Area::new(egui::Id::new("terrain_stale_banner"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -8.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(dialog_theme::palette().warning_background)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Terrain has errors — showing last valid result");
                            if ui.button("Open issues").clicked() {
                                self.terrain_ui.issues_open = true;
                            }
                        });
                    });
            });
    }

    fn center_plan_on_terrain_point(&mut self, point: PlanPoint) {
        let canvas = Rect::from_min_size(Pos2::ZERO, self.last_plan_canvas_size);
        if let Some(transform) = self.current_plan_transform(canvas) {
            let screen = transform.model_to_screen(glam::Vec2::new(point.x as f32, point.y as f32));
            self.plan_view_offset_px +=
                Vec2::new(canvas.center().x - screen.x, canvas.center().y - screen.y);
        }
    }

    pub(super) fn update_terrain_inspector_pointer(
        &mut self,
        point: Option<glam::Vec2>,
        clicked: bool,
    ) {
        if !self.terrain_ui.analysis_open {
            return;
        }
        self.terrain_ui.inspector_hover =
            point.map(|point| PlanPoint::new(point.x as f64, point.y as f64));
        if clicked {
            self.terrain_ui.inspector_pinned = self.terrain_ui.inspector_hover;
        }
    }

    pub(super) fn paint_terrain_plan_handles(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        transform: PlanTransform,
    ) -> bool {
        let selected = self
            .home
            .selected_item_ids()
            .first()
            .and_then(|id| plan_source_for_id(&self.home, id));
        let handles = selected
            .as_ref()
            .map(|source| {
                editable_terrain_plan_handles(
                    self.home.terrain.as_ref(),
                    self.home.drawing_set.as_ref(),
                    source,
                )
            })
            .unwrap_or_default();
        let survey_correction = self.terrain_ui.survey_correction;
        let handles = handles
            .into_iter()
            .filter(|handle| {
                survey_correction
                    || !matches!(
                        handle.source.kind,
                        PlanItemKind::TerrainSurveyPoint
                            | PlanItemKind::TerrainSurveyContour
                            | PlanItemKind::TerrainSurveyBreakline
                            | PlanItemKind::TerrainSurveyRegion
                            | PlanItemKind::TerrainSurveyStep
                            | PlanItemKind::TerrainReferenceLine
                    )
            })
            .collect::<Vec<_>>();
        let mut captured = self.terrain_ui.plan_drag.is_some();
        let primary_pressed =
            ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary));
        if self.terrain_ui.sketch_placing {
            self.paint_sketch_placement(ui, painter, transform, primary_pressed);
            return true;
        }
        for handle in &handles {
            let model = glam::Vec2::new(handle.position.x as f32, handle.position.y as f32);
            let screen = transform.model_to_screen(model);
            let center = Pos2::new(screen.x, screen.y);
            painter.circle_filled(center, 5.0, Color32::from_rgb(43, 139, 112));
            painter.circle_stroke(center, 6.0, Stroke::new(1.0, Color32::WHITE));
            let response = ui.interact(
                Rect::from_center_size(center, Vec2::splat(18.0)),
                ui.id()
                    .with(("terrain-handle", &handle.source.id, handle.index)),
                Sense::click_and_drag(),
            );
            if response.hovered() && primary_pressed {
                self.begin_terrain_handle_drag(handle);
                captured = true;
            }
        }
        if self.terrain_ui.plan_drag.is_some() {
            captured = true;
            let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
            if escape {
                self.cancel_terrain_plan_drag();
            } else if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let model = transform.screen_to_model(glam::Vec2::new(pointer.x, pointer.y));
                let point = PlanPoint::new(model.x as f64, model.y as f64);
                if ui.input(|input| input.pointer.primary_down()) {
                    self.preview_terrain_plan_drag(point);
                } else if ui
                    .input(|input| input.pointer.button_released(egui::PointerButton::Primary))
                {
                    self.commit_terrain_plan_drag();
                }
            }
        }
        captured
    }

    /// `Some(moved)` while a terrain plan drag is active.
    #[cfg(test)]
    pub(super) fn terrain_plan_drag_moved(&self) -> Option<bool> {
        self.terrain_ui.plan_drag.as_ref().map(|drag| drag.moved)
    }

    fn begin_terrain_handle_drag(&mut self, handle: &TerrainPlanHandle) {
        let before = if handle.source.kind == PlanItemKind::SectionMarker {
            TerrainDragBefore::Drawings(self.home.drawing_set.clone())
        } else {
            TerrainDragBefore::Terrain(self.home.terrain.clone())
        };
        self.terrain_ui.plan_drag = Some(TerrainPlanDrag {
            source: handle.source.clone(),
            handle_index: Some(handle.index),
            press: handle.position,
            before,
            moved: false,
        });
    }

    pub(super) fn begin_terrain_object_drag(
        &mut self,
        source: &PrimitiveSource,
        press: glam::Vec2,
    ) -> bool {
        if !is_custom_terrain_source(source.kind) {
            return false;
        }
        let survey = is_survey_source(source.kind);
        if survey && !self.terrain_ui.survey_correction {
            self.status = "Turn on Survey correction mode to edit Existing survey data".into();
            return true;
        }
        let before = if source.kind == PlanItemKind::SectionMarker {
            TerrainDragBefore::Drawings(self.home.drawing_set.clone())
        } else {
            TerrainDragBefore::Terrain(self.home.terrain.clone())
        };
        self.terrain_ui.plan_drag = Some(TerrainPlanDrag {
            source: source.clone(),
            handle_index: None,
            press: PlanPoint::new(press.x as f64, press.y as f64),
            before,
            moved: false,
        });
        true
    }

    fn preview_terrain_plan_drag(&mut self, point: PlanPoint) {
        let Some(drag) = self.terrain_ui.plan_drag.as_mut() else {
            return;
        };
        let changed = match (&drag.before, drag.handle_index) {
            (TerrainDragBefore::Terrain(Some(before)), handle_index) => {
                let operation = match handle_index {
                    Some(index) => TerrainDragOperation::MoveHandle {
                        source: drag.source.clone(),
                        index,
                    },
                    None => TerrainDragOperation::TranslateObject {
                        source: drag.source.clone(),
                        press: drag.press,
                    },
                };
                preview_terrain_drag(before, &operation, point).map(|terrain| {
                    self.home.terrain = Some(terrain);
                })
            }
            (TerrainDragBefore::Drawings(Some(before)), Some(index)) => {
                move_section_marker_handle(before, &drag.source.id, index, point).map(|drawings| {
                    self.home.drawing_set = Some(drawings);
                })
            }
            (TerrainDragBefore::Drawings(Some(before)), None) => translate_section_marker(
                before,
                &drag.source.id,
                point.x - drag.press.x,
                point.y - drag.press.y,
            )
            .map(|drawings| {
                self.home.drawing_set = Some(drawings);
            }),
            _ => None,
        };
        if changed.is_some() {
            drag.moved = true;
            self.invalidate_plan_display_cache();
        }
    }

    fn commit_terrain_plan_drag(&mut self) {
        let Some(drag) = self.terrain_ui.plan_drag.take() else {
            return;
        };
        if !drag.moved {
            return;
        }
        let result = match drag.before {
            TerrainDragBefore::Terrain(before) => TerrainController::commit_gesture(
                &mut self.home,
                &mut self.undo_history,
                before,
                "Move Terrain",
            ),
            TerrainDragBefore::Drawings(before) => {
                let after = self.home.drawing_set.clone();
                self.home.drawing_set = before;
                DrawingSetController::apply(
                    &mut self.home,
                    &mut self.undo_history,
                    after,
                    "Move Section Marker",
                )
            }
        };
        match result {
            Ok(()) => {
                match drag.source.kind {
                    PlanItemKind::TerrainControl => {
                        self.terrain_ui.control_draft = self
                            .home
                            .terrain
                            .as_ref()
                            .and_then(|terrain| terrain.control(&drag.source.id))
                            .cloned();
                    }
                    PlanItemKind::TerrainSurveyPoint => {
                        self.terrain_ui.survey_draft =
                            self.home.terrain.as_ref().and_then(|terrain| {
                                terrain
                                    .existing
                                    .points
                                    .iter()
                                    .find(|point| point.id == drag.source.id)
                                    .cloned()
                            });
                    }
                    _ => {}
                }
                self.finish_terrain_change("Terrain plan edit");
            }
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    fn cancel_terrain_plan_drag(&mut self) {
        let Some(drag) = self.terrain_ui.plan_drag.take() else {
            return;
        };
        let moved = drag.moved;
        match drag.before {
            TerrainDragBefore::Terrain(before) => {
                TerrainController::cancel_gesture(&mut self.home, before)
            }
            TerrainDragBefore::Drawings(before) => self.home.drawing_set = before,
        }
        if moved {
            self.invalidate_plan_display_cache();
        }
        self.terrain_ui.control_draft = self
            .terrain_ui
            .selected_control
            .as_ref()
            .and_then(|id| self.home.terrain.as_ref()?.control(id))
            .cloned();
        self.terrain_ui.survey_draft = self.home.selected_item_ids().first().and_then(|id| {
            self.home
                .terrain
                .as_ref()?
                .existing
                .points
                .iter()
                .find(|point| &point.id == id)
                .cloned()
        });
        self.status = "Terrain plan edit canceled".into();
    }

    pub(super) fn delete_selected_terrain(&mut self) -> Option<Result<(), String>> {
        let selected = self.home.selected_item_ids().to_vec();
        if selected.is_empty() {
            return None;
        }
        let mut terrain = self.home.terrain.clone();
        let mut drawings = self.home.drawing_set.clone();
        let mut terrain_changed = false;
        let mut drawings_changed = false;
        let correction = self.terrain_ui.survey_correction;
        for id in &selected {
            if let Some(value) = terrain.as_mut() {
                let before = value.grading.len();
                value.grading.retain(|control| &control.id != id);
                terrain_changed |= before != value.grading.len();
                if value.existing.sketch.point(id).is_some() {
                    terrain_changed |= value.existing.sketch.remove_point(id);
                    continue;
                }
                if value.existing.sketch.link(id).is_some() {
                    terrain_changed |= value.existing.sketch.remove_link(id);
                    continue;
                }
                let is_survey = value.existing.points.iter().any(|item| &item.id == id)
                    || value.existing.contours.iter().any(|item| &item.id == id)
                    || value.existing.breaklines.iter().any(|item| &item.id == id)
                    || value.existing.regions.iter().any(|item| &item.id == id)
                    || value.existing.steps.iter().any(|item| &item.id == id)
                    || value
                        .existing
                        .reference_lines
                        .iter()
                        .any(|item| &item.id == id);
                if is_survey && !correction {
                    return Some(Err(
                        "Turn on Survey correction mode before deleting Existing survey objects."
                            .into(),
                    ));
                }
                if is_survey {
                    value.existing.points.retain(|item| &item.id != id);
                    value.existing.contours.retain(|item| &item.id != id);
                    value.existing.breaklines.retain(|item| &item.id != id);
                    value.existing.regions.retain(|item| &item.id != id);
                    value.existing.steps.retain(|item| &item.id != id);
                    value.existing.reference_lines.retain(|item| &item.id != id);
                    terrain_changed = true;
                }
            }
            if let Some(value) = drawings.as_mut() {
                let before = value.views.len();
                value.views.retain(|view| &view.id != id);
                if before != value.views.len() {
                    for sheet in &mut value.sheets {
                        sheet.viewports.retain(|viewport| &viewport.view_id != id);
                    }
                    value
                        .annotations
                        .retain(|annotation| &annotation.view_id != id);
                    drawings_changed = true;
                }
            }
        }
        if terrain_changed && drawings_changed {
            return Some(Err(
                "Delete terrain controls and section markers separately.".into(),
            ));
        }
        if terrain_changed {
            // A sketch-only terrain whose last point went away has nothing left to evaluate.
            if terrain
                .as_ref()
                .is_some_and(|value| value.existing.is_empty())
            {
                terrain = None;
            }
            let result = TerrainController::apply(
                &mut self.home,
                &mut self.undo_history,
                terrain,
                if correction {
                    "Correct Survey"
                } else {
                    "Delete Terrain Control"
                },
            );
            if result.is_ok() {
                self.home.set_selected_items(Vec::new());
                self.terrain_ui.control_draft = None;
                self.terrain_ui.survey_draft = None;
            }
            return Some(result);
        }
        if drawings_changed {
            let result = DrawingSetController::apply(
                &mut self.home,
                &mut self.undo_history,
                drawings,
                "Delete Section Marker",
            );
            if result.is_ok() {
                self.home.set_selected_items(Vec::new());
            }
            return Some(result);
        }
        None
    }

    pub(super) fn finish_terrain_change(&mut self, status: impl Into<String>) {
        self.save_undo_level += 1;
        self.home.modified = true;
        self.status = status.into();
        let ready = self
            .home
            .terrain
            .as_ref()
            .is_none_or(|terrain| self.terrain_ui.evaluator.current(terrain).is_some());
        if ready {
            self.invalidate_plan_display_cache();
            self.refresh_terrain_geometry();
        } else if let Some(terrain) = &self.home.terrain
            && terrain.display.auto_rebuild
        {
            self.terrain_ui.evaluator.request(terrain, false);
            self.status.push_str(" · Rebuilding terrain…");
        }
    }

    pub(super) fn refresh_terrain_geometry(&mut self) {
        if TerrainController::synchronize_terrain_furniture(&mut self.home) {
            self.invalidate_furniture_table_cache();
        }
        // Placement commands already write the model elevation, so the sync
        // above may report no change. Update loaded instances as well before
        // the geometry worker snapshots this home; otherwise the renderer
        // receives the new terrain with furniture at its previous height.
        fn refresh_models(
            home: &Home,
            models: &mut Option<Arc<SceneFurnitureModels>>,
            hash: &mut u64,
        ) {
            if let Some(previous) = models {
                let next = previous.with_cached_state(home);
                if next.instances != previous.instances {
                    *models = Some(Arc::new(next));
                    *hash = hash.wrapping_add(1);
                }
            }
        }
        refresh_models(
            &self.home,
            &mut self.furniture_models,
            &mut self.furniture_models_hash,
        );
        refresh_models(
            &self.home,
            &mut self.unreal_furniture_models,
            &mut self.unreal_furniture_models_hash,
        );
        let updated = self
            .environment_3d
            .as_ref()
            .and_then(|env| env.with_updated_terrain(&self.home));
        let unreal_updated = self
            .unreal_environment_3d
            .as_ref()
            .and_then(|env| env.with_updated_terrain(&self.home));
        if let (Some(environment), Some(unreal_environment)) = (updated, unreal_updated) {
            self.environment_3d_hash = environment.semantic_hash64();
            self.unreal_environment_3d_hash = unreal_environment.semantic_hash64();
            self.environment_3d = Some(Arc::new(environment));
            self.unreal_environment_3d = Some(Arc::new(unreal_environment));
            // An older asset worker must not overwrite the terrain just edited.
            if self.scene_assets_job.is_some() {
                self.scene_assets_generation = self.scene_assets_generation.wrapping_add(1);
            }
            self.invalidate_scene_geometry();
        } else {
            self.refresh_scene_assets();
        }
    }

    // ----- Elevation points (sketch terrain) -----

    fn open_elevation_sketch(&mut self) {
        if !self.terrain_ui.sketch_open {
            let key = format!("{VISUAL_PROPERTY_PREFIX}CatalogPaneDividerLocation");
            self.terrain_ui.sketch_previous_catalog_divider =
                self.home.properties.get(&key).cloned();
            self.home.properties.insert(key, "160".to_owned());
        }
        self.terrain_ui.sketch_open = true;
        self.terrain_ui.sketch_tab_active = true;
        if self
            .home
            .terrain
            .as_ref()
            .is_some_and(|t| t.display.hide_surroundings)
        {
            self.apply_sketch_edit("Show Surroundings", |terrain| {
                terrain.display.hide_surroundings = false;
                true
            });
        }
        self.terrain_ui.sketch_next_height_cm = self
            .home
            .terrain
            .as_ref()
            .and_then(|t| t.existing.sketch.points.last())
            .map_or(0.0, |p| p.elevation);
        let no_points = self
            .home
            .terrain
            .as_ref()
            .is_none_or(|terrain| terrain.existing.sketch.points.is_empty());
        if no_points {
            self.set_sketch_placing(true);
        }
    }

    /// The terrain the sketch edits: the home's, or a fresh one covering the
    /// Site. Terrain is only created once there is something to evaluate, so
    /// opening the window never leaves an empty, erroring terrain behind.
    fn sketch_terrain(&self) -> Terrain {
        self.home.terrain.clone().unwrap_or_else(|| {
            let mut terrain = Terrain::default();
            sync_sketch_extent(&mut terrain, self.home.site.as_ref());
            terrain
        })
    }

    fn set_sketch_placing(&mut self, placing: bool) {
        self.terrain_ui.sketch_placing = placing;
        self.status = if placing {
            "Click the plan to place elevation points · Esc to finish".into()
        } else {
            "Elevation point placement finished".into()
        };
    }

    fn paint_sketch_placement(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        transform: PlanTransform,
        primary_pressed: bool,
    ) {
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.set_sketch_placing(false);
            return;
        }
        let canvas = painter.clip_rect();
        let Some(pointer) = ui.ctx().pointer_latest_pos() else {
            return;
        };
        // Floating windows over the plan must keep their clicks.
        let over_plan =
            canvas.contains(pointer) && ui.ctx().layer_id_at(pointer) == Some(ui.layer_id());
        if !over_plan {
            return;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        let model = transform.screen_to_model(glam::Vec2::new(pointer.x, pointer.y));
        let point = PlanPoint::new(model.x as f64, model.y as f64);
        let accent = Color32::from_rgb(43, 122, 75);
        if let Some(last) = self
            .home
            .terrain
            .as_ref()
            .and_then(|terrain| terrain.existing.sketch.points.last())
        {
            let last_screen = transform.model_to_screen(glam::Vec2::new(
                last.position.x as f32,
                last.position.y as f32,
            ));
            painter.line_segment(
                [Pos2::new(last_screen.x, last_screen.y), pointer],
                Stroke::new(1.5, accent.gamma_multiply(0.7)),
            );
        }
        painter.circle_stroke(pointer, 7.0, Stroke::new(1.5, accent));
        painter.circle_filled(pointer, 2.0, accent);
        if primary_pressed {
            self.place_sketch_point_at(point);
        }
    }

    fn place_sketch_point_at(&mut self, point: PlanPoint) {
        let mut terrain = self.sketch_terrain();
        if let Some(existing) = terrain
            .existing
            .sketch
            .points
            .iter()
            .find(|p| p.position.distance(point) < 1.0)
        {
            self.home.set_selected_items(vec![existing.id.clone()]);
            self.status = "Point already here. Edit its height in Elevation Points.".into();
            return;
        }
        let elevation = self.terrain_ui.sketch_next_height_cm;
        let id = place_sketch_point(&mut terrain, self.home.site.as_ref(), point, elevation);
        let count = terrain.existing.sketch.points.len();
        match TerrainController::apply(
            &mut self.home,
            &mut self.undo_history,
            Some(terrain),
            "Place Elevation Point",
        ) {
            Ok(()) => {
                self.home.set_selected_items(vec![id]);
                self.finish_terrain_change(if count == 1 {
                    "Reference point placed at 0 · click again to add points with heights"
                        .to_owned()
                } else {
                    format!("Elevation point P{count} placed · set its height in Elevation Points")
                });
            }
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    /// Applies an edit of the sketch as one undo step. A terrain whose last
    /// ground data was removed is dropped rather than left erroring.
    fn apply_sketch_edit(&mut self, label: &str, edit: impl FnOnce(&mut Terrain) -> bool) -> bool {
        let mut terrain = self.sketch_terrain();
        if !edit(&mut terrain) {
            return false;
        }
        let next = (!terrain.existing.is_empty()).then_some(terrain);
        match TerrainController::apply(&mut self.home, &mut self.undo_history, next, label) {
            Ok(()) => {
                self.finish_terrain_change(label);
                true
            }
            Err(error) => {
                self.terrain_ui.error = Some(error);
                false
            }
        }
    }

    /// Live edit during a drag: the first call snapshots the terrain, later
    /// calls mutate it in place; [`Self::end_sketch_gesture`] commits one step.
    fn sketch_gesture_edit(&mut self, edit: impl FnOnce(&mut Terrain)) {
        let before = self.home.terrain.clone();
        if let Some(terrain) = self.home.terrain.as_mut() {
            edit(terrain);
            if before == self.home.terrain {
                return;
            }
            if self.terrain_ui.sketch_gesture_before.is_none() {
                self.terrain_ui.sketch_gesture_before = Some(before);
            }
            self.invalidate_plan_display_cache();
            if let Some(terrain) = &self.home.terrain
                && terrain.display.auto_rebuild
            {
                self.terrain_ui.evaluator.request(terrain, false);
            }
        }
    }

    fn end_sketch_gesture(&mut self, label: &str) {
        let Some(before) = self.terrain_ui.sketch_gesture_before.take() else {
            return;
        };
        if before == self.home.terrain {
            return;
        }
        match TerrainController::commit_gesture(
            &mut self.home,
            &mut self.undo_history,
            before,
            label,
        ) {
            Ok(()) => self.finish_terrain_change(label),
            Err(error) => self.terrain_ui.error = Some(error),
        }
    }

    pub(super) fn furniture_workspace(&mut self, ui: &mut egui::Ui) {
        if self.terrain_ui.sketch_open && self.home.site.is_none() {
            self.close_elevation_sketch();
        }
        if !self.terrain_ui.sketch_open {
            self.furniture_table(ui);
            return;
        }
        ui.horizontal(|ui| {
            if ui
                .selectable_label(!self.terrain_ui.sketch_tab_active, "Furniture")
                .clicked()
            {
                self.terrain_ui.sketch_tab_active = false;
                self.set_sketch_placing(false);
            }
            if ui
                .selectable_label(self.terrain_ui.sketch_tab_active, "Elevation Points")
                .clicked()
            {
                self.terrain_ui.sketch_tab_active = true;
            }
            if ui
                .small_button("×")
                .on_hover_text("Close Elevation Points")
                .clicked()
            {
                self.close_elevation_sketch();
            }
        });
        ui.separator();
        if self.terrain_ui.sketch_open && self.terrain_ui.sketch_tab_active {
            self.show_elevation_sketch_pane(ui);
        } else {
            // The table paints its entire card. Give it a child rectangle
            // below the tabs so its background cannot cover their labels.
            ui.allocate_ui(ui.available_size(), |ui| self.furniture_table(ui));
        }
    }

    fn close_elevation_sketch(&mut self) {
        self.terrain_ui.sketch_open = false;
        self.terrain_ui.sketch_tab_active = false;
        self.set_sketch_placing(false);
        self.end_sketch_gesture("Edit Elevation Link");
        let key = format!("{VISUAL_PROPERTY_PREFIX}CatalogPaneDividerLocation");
        if let Some(previous) = self.terrain_ui.sketch_previous_catalog_divider.take() {
            self.home.properties.insert(key, previous);
        } else {
            self.home.properties.remove(&key);
        }
    }

    fn show_elevation_sketch_pane(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.terrain_ui.sketch_open {
            if self.terrain_ui.sketch_placing {
                self.terrain_ui.sketch_placing = false;
            }
            return;
        }
        if self.home.site.is_none() {
            // The sketch is meaningless without a Site to cover.
            self.terrain_ui.sketch_open = false;
            self.terrain_ui.sketch_placing = false;
            return;
        }
        let terrain = self.sketch_terrain();
        let sketch = terrain.existing.sketch.clone();
        // Follow plan selection into the window.
        let selected_ids = self.home.selected_item_ids().to_vec();
        if let Some(link) = selected_ids
            .iter()
            .find_map(|id| sketch.link(id))
            .map(|link| link.id.clone())
        {
            self.terrain_ui.selected_link = Some(link);
        } else if let Some(point) = selected_ids.iter().find_map(|id| sketch.point(id)) {
            // A selected point shows the link that ends at it.
            self.terrain_ui.selected_link = sketch
                .links
                .iter()
                .rev()
                .find(|link| link.end == point.id || link.start == point.id)
                .map(|link| link.id.clone());
        }
        if self
            .terrain_ui
            .selected_link
            .as_ref()
            .is_some_and(|id| sketch.link(id).is_none())
        {
            self.terrain_ui.selected_link = None;
        }

        let (factor, unit) = terrain_length_unit(self.shell.state().unit);
        let mut show_surroundings = !terrain.display.hide_surroundings;
        let mut placing = self.terrain_ui.sketch_placing;
        let mut next_height = self.terrain_ui.sketch_next_height_cm / factor;
        let mut select_item: Option<ObjectId> = None;
        let mut set_reference: Option<ObjectId> = None;
        let mut delete_point: Option<ObjectId> = None;
        let mut delete_link: Option<ObjectId> = None;
        let mut toggle_point: Option<(ObjectId, bool)> = None;
        let mut toggle_link: Option<(ObjectId, bool)> = None;
        let mut elevation_edit: Option<(ObjectId, f64, SketchEditPhase)> = None;
        let mut new_link: Option<(ObjectId, ObjectId)> = None;
        let mut straighten: Option<ObjectId> = None;
        let mut bend_edit: Option<(ObjectId, SketchBend, SketchEditPhase)> = None;
        let mut clear_all = false;
        let link_pair_id = egui::Id::new("terrain_sketch_new_link");
        let mut pair: (Option<ObjectId>, Option<ObjectId>) = ctx
            .data(|data| data.get_temp(link_pair_id))
            .unwrap_or_default();
        let selected_link = self.terrain_ui.selected_link.clone();

        egui::ScrollArea::vertical()
            .id_salt("terrain_sketch_pane")
            .auto_shrink([false,false])
            .show(ui, |ui| {
                let palette = dialog_theme::palette();
                ui.label(
                    "Place the first point at 0. Negative heights lower the ground. \
                     Click a link to bend its slope. Changes appear in 3D as you edit.",
                );
                ui.checkbox(&mut show_surroundings, "Show surroundings");
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(placing, if placing { "● Placing points…" } else { "+ Place points" })
                        .on_hover_text("Click the plan to add points. Esc finishes.")
                        .clicked()
                    {
                        placing = !placing;
                    }
                    if ui
                        .add_enabled(!sketch.points.is_empty(), egui::Button::new("Clear all"))
                        .clicked()
                    {
                        clear_all = true;
                    }
                    if placing {
                        ui.colored_label(palette.info_text, "Click the plan · Esc to finish");
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(format!("Next point height ({unit})"));
                    ui.add_enabled_ui(!sketch.points.is_empty(), |ui| {
                        ui.add_sized([88.0, 20.0], egui::DragValue::new(&mut next_height).speed(0.01).fixed_decimals(2));
                    });
                    if sketch.points.is_empty() { ui.weak("First point = 0"); }
                });
                ui.separator();

                ui.strong("Points");
                if sketch.points.is_empty() {
                    ui.label("No elevation points yet. Use “Place points” and click the plan.");
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("terrain_sketch_points")
                        .max_height(180.0)
                        .show(ui, |ui| {
                            egui::Grid::new("terrain_sketch_points_grid")
                                .num_columns(5)
                                .spacing([6.0, 4.0])
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.label(RichText::new("Ref").weak());
                                    ui.label(RichText::new("Point").weak());
                                    ui.label(RichText::new(format!("Height ({unit})")).weak());
                                    ui.label(RichText::new("On").weak());
                                    ui.label("");
                                    ui.end_row();
                                    for point in &sketch.points {
                                        let is_reference =
                                            sketch.reference.as_ref() == Some(&point.id);
                                        if ui
                                            .radio(is_reference, "")
                                            .on_hover_text("Make this the zero reference")
                                            .clicked()
                                            && !is_reference
                                        {
                                            set_reference = Some(point.id.clone());
                                        }
                                        let selected = selected_ids.contains(&point.id);
                                        if ui
                                            .selectable_label(
                                                selected,
                                                sketch_point_label(&sketch, &point.id),
                                            )
                                            .on_hover_text(format!("Position: {:.2}, {:.2} {unit}",point.position.x/factor,point.position.y/factor))
                                            .clicked()
                                        {
                                            select_item = Some(point.id.clone());
                                        }
                                        if is_reference {
                                            ui.label(RichText::new("0 (reference)").weak());
                                        } else {
                                            let mut value = point.elevation / factor;
                                            let prefix = if value >= 0.0 { "+" } else { "" };
                                            let response = ui.add_sized([88.0, 20.0],
                                                egui::DragValue::new(&mut value)
                                                    .speed(0.01)
                                                    .fixed_decimals(2)
                                                    .prefix(prefix),
                                            );
                                            let phase = sketch_edit_phase(&response);
                                            if let Some(phase) = phase {
                                                elevation_edit =
                                                    Some((point.id.clone(), value * factor, phase));
                                            }
                                        }
                                        let mut enabled = point.enabled;
                                        if ui.checkbox(&mut enabled, "").changed() {
                                            toggle_point = Some((point.id.clone(), enabled));
                                        }
                                        if ui
                                            .button("🗑")
                                            .on_hover_text("Delete point and its links")
                                            .clicked()
                                        {
                                            delete_point = Some(point.id.clone());
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                }
                ui.separator();

                ui.strong("Links");
                if sketch.points.len() >= 2 {
                    ui.horizontal(|ui| {
                        ui.label("Join");
                        for (slot, value) in [("a", &mut pair.0), ("b", &mut pair.1)] {
                            egui::ComboBox::from_id_salt(("terrain_sketch_link_end", slot))
                                .selected_text(
                                    value
                                        .as_ref()
                                        .map_or_else(|| "…".to_owned(), |id| sketch_point_label(&sketch, id)),
                                )
                                .show_ui(ui, |ui| {
                                    for point in &sketch.points {
                                        ui.selectable_value(
                                            value,
                                            Some(point.id.clone()),
                                            sketch_point_label(&sketch, &point.id),
                                        );
                                    }
                                });
                        }
                        let can_link = matches!((&pair.0, &pair.1), (Some(a), Some(b)) if a != b && sketch.link_between(a, b).is_none());
                        if ui
                            .add_enabled(can_link, egui::Button::new("+ Link"))
                            .clicked()
                            && let (Some(a), Some(b)) = (pair.0.clone(), pair.1.clone())
                        {
                            new_link = Some((a, b));
                        }
                    });
                }
                if sketch.links.is_empty() {
                    ui.label("Points are linked in placement order; add more links to shape the ground between other pairs.");
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("terrain_sketch_links")
                        .max_height(140.0)
                        .show(ui, |ui| {
                            for link in &sketch.links {
                                let view = LinkProfileView::new(&sketch, link);
                                ui.horizontal(|ui| {
                                    let mut enabled = link.enabled;
                                    if ui.checkbox(&mut enabled, "").changed() {
                                        toggle_link = Some((link.id.clone(), enabled));
                                    }
                                    let is_selected = selected_link.as_ref() == Some(&link.id);
                                    let label = match &view {
                                        Some(view) => format!(
                                            "{} → {} · Δ {}{:.2} {unit} · {}{}",
                                            sketch_point_label(&sketch, &link.start),
                                            sketch_point_label(&sketch, &link.end),
                                            if view.rise_cm() >= 0.0 { "+" } else { "" },
                                            view.rise_cm() / factor,
                                            format_grade(view.grade(), terrain.display.slope_unit),
                                            if link.bend.is_some() { " · curved" } else { "" },
                                        ),
                                        None => format!(
                                            "{} → {} · coincident points",
                                            sketch_point_label(&sketch, &link.start),
                                            sketch_point_label(&sketch, &link.end),
                                        ),
                                    };
                                    if ui.selectable_label(is_selected, label).clicked() {
                                        select_item = Some(link.id.clone());
                                    }
                                    if ui.button("🗑").on_hover_text("Delete link").clicked() {
                                        delete_link = Some(link.id.clone());
                                    }
                                });
                            }
                        });
                }
                ui.separator();

                ui.strong("Profile");
                match selected_link
                    .as_ref()
                    .and_then(|id| sketch.link(id))
                    .and_then(|link| LinkProfileView::new(&sketch, link).map(|view| (link, view)))
                {
                    Some((link, view)) => {
                        ui.label(format!(
                            "{} → {} · run {:.2} {unit} · rise {}{:.2} {unit} · {}",
                            sketch_point_label(&sketch, &link.start),
                            sketch_point_label(&sketch, &link.end),
                            view.run_cm / factor,
                            if view.rise_cm() >= 0.0 { "+" } else { "" },
                            view.rise_cm() / factor,
                            format_grade(view.grade(), terrain.display.slope_unit),
                        ));
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(link.bend.is_some(), egui::Button::new("Straight"))
                                .on_hover_text("Remove the bend; the ground slopes evenly")
                                .clicked()
                            {
                                straighten = Some(link.id.clone());
                            }
                            match link.bend {
                                Some(bend) => ui.label(format!(
                                    "Bend at {:.0} % of the run · {}{:.2} {unit}",
                                    bend.station * 100.0,
                                    if bend.elevation >= 0.0 { "+" } else { "" },
                                    bend.elevation / factor
                                )),
                                None => ui.label(RichText::new("Straight slope · drag the dot on the hypotenuse to bend it").weak()),
                            };
                        });
                        if let Some((bend, phase)) = paint_link_profile_editor(ui, &view, &sketch, link, factor, unit) {
                            bend_edit = Some((link.id.clone(), bend, phase));
                        }
                    }
                    None => {
                        ui.label(RichText::new("Select a link to edit its slope profile.").weak());
                    }
                }
            });

        ctx.data_mut(|data| data.insert_temp(link_pair_id, pair));
        if show_surroundings == terrain.display.hide_surroundings {
            self.apply_sketch_edit("Show Surroundings", |terrain| {
                terrain.display.hide_surroundings = !show_surroundings;
                true
            });
        }
        if placing != self.terrain_ui.sketch_placing {
            self.set_sketch_placing(placing);
        }
        self.terrain_ui.sketch_next_height_cm = next_height * factor;
        if let Some(id) = select_item {
            if sketch.link(&id).is_some() {
                self.terrain_ui.selected_link = Some(id.clone());
            }
            self.home.set_selected_items(vec![id]);
            self.invalidate_plan_display_cache();
        }
        if let Some(id) = set_reference {
            self.apply_sketch_edit("Set Elevation Reference", |terrain| {
                terrain.existing.sketch.set_reference(&id)
            });
        }
        if let Some((id, enabled)) = toggle_point {
            self.apply_sketch_edit(
                if enabled {
                    "Enable Elevation Point"
                } else {
                    "Disable Elevation Point"
                },
                |terrain| match terrain.existing.sketch.point_mut(&id) {
                    Some(point) => {
                        point.enabled = enabled;
                        true
                    }
                    None => false,
                },
            );
        }
        if let Some((id, enabled)) = toggle_link {
            self.apply_sketch_edit(
                if enabled {
                    "Enable Elevation Link"
                } else {
                    "Disable Elevation Link"
                },
                |terrain| match terrain.existing.sketch.link_mut(&id) {
                    Some(link) => {
                        link.enabled = enabled;
                        true
                    }
                    None => false,
                },
            );
        }
        if let Some((id, elevation_cm, phase)) = elevation_edit {
            let edit = move |terrain: &mut Terrain| match terrain.existing.sketch.point_mut(&id) {
                Some(point) if point.elevation != elevation_cm => {
                    point.elevation = elevation_cm;
                    true
                }
                _ => false,
            };
            match phase {
                SketchEditPhase::Typed => {
                    self.apply_sketch_edit("Set Elevation Point Height", edit);
                }
                SketchEditPhase::Dragging => self.sketch_gesture_edit(|terrain| {
                    edit(terrain);
                }),
                SketchEditPhase::DragEnd => {
                    self.sketch_gesture_edit(|terrain| {
                        edit(terrain);
                    });
                    self.end_sketch_gesture("Set Elevation Point Height");
                }
            }
        }
        if let Some((a, b)) = new_link {
            let mut created = None;
            self.apply_sketch_edit("Add Elevation Link", |terrain| {
                created = terrain.existing.sketch.add_link(a, b);
                created.is_some()
            });
            if let Some(id) = created {
                self.terrain_ui.selected_link = Some(id.clone());
                self.home.set_selected_items(vec![id]);
            }
        }
        if let Some(id) = straighten {
            self.apply_sketch_edit("Straighten Elevation Link", |terrain| {
                match terrain.existing.sketch.link_mut(&id) {
                    Some(link) => link.bend.take().is_some(),
                    None => false,
                }
            });
        }
        if let Some((id, bend, phase)) = bend_edit {
            let edit = move |terrain: &mut Terrain| {
                if let Some(link) = terrain.existing.sketch.link_mut(&id) {
                    link.bend = Some(bend.clamped());
                }
            };
            match phase {
                SketchEditPhase::Typed | SketchEditPhase::Dragging => {
                    self.sketch_gesture_edit(edit)
                }
                SketchEditPhase::DragEnd => {
                    self.sketch_gesture_edit(edit);
                    self.end_sketch_gesture("Bend Elevation Link");
                }
            }
        }
        if let Some(id) = delete_link {
            self.apply_sketch_edit("Delete Elevation Link", |terrain| {
                terrain.existing.sketch.remove_link(&id)
            });
        }
        if let Some(id) = delete_point {
            if self.apply_sketch_edit("Delete Elevation Point", |terrain| {
                terrain.existing.sketch.remove_point(&id)
            }) {
                self.home.set_selected_items(Vec::new());
            }
        }
        if clear_all {
            if self.apply_sketch_edit("Clear Elevation Points", |terrain| {
                let had = !terrain.existing.sketch.is_empty();
                terrain.existing.sketch = Default::default();
                had
            }) {
                self.home.set_selected_items(Vec::new());
                self.terrain_ui.selected_link = None;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SketchEditPhase {
    /// A typed or stepped value: one undo step right away.
    Typed,
    /// Pointer drag in progress: mutate live, commit later.
    Dragging,
    /// The drag ended this frame: mutate and commit one undo step.
    DragEnd,
}

pub(super) fn is_elevation_sketch_undo_key(key: &str) -> bool {
    matches!(
        key,
        "Place Elevation Point"
            | "Set Elevation Reference"
            | "Set Elevation Point Height"
            | "Enable Elevation Point"
            | "Disable Elevation Point"
            | "Enable Elevation Link"
            | "Disable Elevation Link"
            | "Add Elevation Link"
            | "Straighten Elevation Link"
            | "Bend Elevation Link"
            | "Edit Elevation Link"
            | "Delete Elevation Link"
            | "Delete Elevation Point"
            | "Clear Elevation Points"
            | "Place Objects on Terrain"
            | "Show Surroundings"
    )
}

fn sketch_edit_phase(response: &egui::Response) -> Option<SketchEditPhase> {
    if response.drag_stopped() {
        Some(SketchEditPhase::DragEnd)
    } else if response.dragged() && response.changed() {
        Some(SketchEditPhase::Dragging)
    } else if response.changed() {
        Some(SketchEditPhase::Typed)
    } else {
        None
    }
}

/// The run/rise right triangle with the ground profile and its draggable bend
/// dot. Returns the new bend while the dot is being dragged.
fn paint_link_profile_editor(
    ui: &mut egui::Ui,
    view: &LinkProfileView,
    sketch: &sh3d_core::terrain::ElevationSketch,
    link: &sh3d_core::terrain::SketchLink,
    factor: f64,
    unit: &str,
) -> Option<(SketchBend, SketchEditPhase)> {
    let palette = dialog_theme::palette();
    let theme = theme::palette();
    let height = 220.0_f32;
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme.editor);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    let margin = egui::Margin {
        left: 56,
        right: 84,
        top: 20,
        bottom: 30,
    };
    let plot = rect - margin;
    if plot.width() < 40.0 || plot.height() < 40.0 {
        return None;
    }
    // Changing the vertical scale under the pointer creates a feedback loop:
    // dragging raises the bend, which rescales the plot and raises it again.
    // Keep one coordinate system for the whole drag, then fit the plot on release.
    let range_id = response.id.with(("sketch-profile-drag-range", &link.id));
    let (low, high) = ui
        .ctx()
        .data(|data| data.get_temp::<(f64, f64)>(range_id))
        .unwrap_or_else(|| view.elevation_range());
    let to_screen = |station: f64, elevation: f64| {
        let (u, v) = (station, (elevation - low) / (high - low));
        Pos2::new(
            plot.left() + u as f32 * plot.width(),
            plot.bottom() - v as f32 * plot.height(),
        )
    };
    let start = to_screen(0.0, view.start_elevation);
    let end = to_screen(1.0, view.end_elevation);
    let corner = Pos2::new(end.x, start.y);
    let axis = Stroke::new(1.0, theme.border);
    // Legs of the right triangle: run along the bottom, rise at the end.
    painter.line_segment([start, corner], axis);
    painter.line_segment([corner, end], axis);
    // Hypotenuse: the straight slope between the two points.
    painter.line_segment(
        [start, end],
        Stroke::new(1.0, theme.text.gamma_multiply(0.35)),
    );
    // Reference level.
    let zero = to_screen(0.0, 0.0);
    if plot.y_range().contains(zero.y) {
        painter.line_segment(
            [
                Pos2::new(plot.left(), zero.y),
                Pos2::new(plot.right(), zero.y),
            ],
            Stroke::new(1.0, palette.info_text.gamma_multiply(0.5)),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, zero.y),
            egui::Align2::RIGHT_CENTER,
            "0",
            egui::FontId::proportional(11.0),
            palette.info_text,
        );
    }
    // Ground profile.
    let accent = Color32::from_rgb(43, 122, 75);
    let curve = view
        .curve()
        .into_iter()
        .map(|(station, elevation)| to_screen(station, elevation))
        .collect::<Vec<_>>();
    if curve.len() >= 2 {
        painter.add(egui::Shape::line(curve, Stroke::new(2.5, accent)));
    }
    // Ground fill under the profile for readability.
    for point in [start, end] {
        painter.circle_filled(point, 4.0, accent);
        painter.circle_stroke(point, 5.0, Stroke::new(1.0, Color32::WHITE));
    }
    let text = egui::FontId::proportional(11.0);
    painter.text(
        Pos2::new(start.x, plot.bottom() + 6.0),
        egui::Align2::LEFT_TOP,
        format!(
            "{} · {}{:.2} {unit}",
            sketch_point_label(sketch, &link.start),
            if view.start_elevation >= 0.0 { "+" } else { "" },
            view.start_elevation / factor
        ),
        text.clone(),
        theme.text,
    );
    painter.text(
        Pos2::new(end.x, plot.bottom() + 6.0),
        egui::Align2::RIGHT_TOP,
        format!(
            "{} · {}{:.2} {unit}",
            sketch_point_label(sketch, &link.end),
            if view.end_elevation >= 0.0 { "+" } else { "" },
            view.end_elevation / factor
        ),
        text.clone(),
        theme.text,
    );
    painter.text(
        Pos2::new((start.x + corner.x) * 0.5, corner.y + 4.0),
        egui::Align2::CENTER_TOP,
        format!("run {:.2} {unit}", view.run_cm / factor),
        text.clone(),
        theme.text.gamma_multiply(0.7),
    );
    painter.text(
        Pos2::new(corner.x + 4.0, (corner.y + end.y) * 0.5),
        egui::Align2::LEFT_CENTER,
        format!(
            "rise {}{:.2}",
            if view.rise_cm() >= 0.0 { "+" } else { "" },
            view.rise_cm() / factor
        ),
        text,
        theme.text.gamma_multiply(0.7),
    );

    // Bend dot: on the hypotenuse while straight, else where the user left it.
    let bend = link
        .bend
        .or_else(|| sketch.default_bend(link))
        .unwrap_or(SketchBend {
            station: 0.5,
            elevation: (view.start_elevation + view.end_elevation) * 0.5,
        });
    let dot = to_screen(bend.station, bend.elevation);
    let handle_rect = Rect::from_center_size(dot, Vec2::splat(22.0));
    let dot_response = ui.interact(
        handle_rect,
        response.id.with(("sketch-bend", &link.id)),
        Sense::click_and_drag(),
    );
    // A press and move may arrive before egui picks a widget at the press
    // position. Capture the handle from the event position and retain it until
    // release, including gestures completed entirely within one frame.
    let drag_id = response.id.with(("sketch-profile-drag", &link.id));
    let mut drag = ui.ctx().data(|data| data.get_temp::<(Pos2, bool)>(drag_id));
    let mut gesture_pointer = None;
    let mut gesture_ended = false;
    ui.input(|input| {
        for event in &input.events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } if ui.is_enabled() && handle_rect.contains(*pos) => {
                    drag = Some((*pos, false));
                }
                egui::Event::PointerMoved(pos) => {
                    if let Some((origin, moved)) = drag.as_mut() {
                        *moved |= origin.distance(*pos) >= 6.0;
                        if *moved {
                            gesture_pointer = Some(*pos);
                        }
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => {
                    if let Some((origin, moved)) = drag.take()
                        && (moved || origin.distance(*pos) >= 6.0)
                    {
                        gesture_pointer = Some(*pos);
                        gesture_ended = true;
                    }
                }
                egui::Event::PointerGone => {
                    if drag.take().is_some_and(|(_, moved)| moved) {
                        gesture_pointer = Some(dot);
                        gesture_ended = true;
                    }
                }
                _ => {}
            }
        }
    });
    ui.ctx().data_mut(|data| {
        if let Some(drag) = drag {
            data.insert_temp(drag_id, drag);
            data.insert_temp(range_id, (low, high));
        } else {
            data.remove::<(Pos2, bool)>(drag_id);
            data.remove::<(f64, f64)>(range_id);
        }
    });
    let hovered = dot_response.hovered() || drag.is_some_and(|(_, moved)| moved);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        // Guides from the dot to both legs while handling it.
        let guide = Stroke::new(1.0, accent.gamma_multiply(0.5));
        painter.line_segment([dot, Pos2::new(dot.x, start.y)], guide);
        painter.line_segment([dot, Pos2::new(start.x, dot.y)], guide);
    }
    painter.circle_filled(dot, if hovered { 7.0 } else { 6.0 }, Color32::WHITE);
    painter.circle_stroke(
        dot,
        if hovered { 7.0 } else { 6.0 },
        Stroke::new(2.0, accent),
    );
    if dot_response.dragged() || dot_response.drag_stopped() || gesture_pointer.is_some() {
        let pointer = gesture_pointer
            .or_else(|| dot_response.interact_pointer_pos())
            .unwrap_or(dot);
        let u = f64::from((pointer.x - plot.left()) / plot.width());
        let v = f64::from((plot.bottom() - pointer.y) / plot.height());
        let new_bend = SketchBend {
            station: u,
            elevation: low + v.clamp(0.0, 1.0) * (high - low),
        }
        .clamped();
        let ended = dot_response.drag_stopped() || gesture_ended;
        let phase = if ended {
            SketchEditPhase::DragEnd
        } else {
            SketchEditPhase::Dragging
        };
        if ended {
            ui.ctx()
                .data_mut(|data| data.remove::<(f64, f64)>(range_id));
        }
        return Some((new_bend, phase));
    }
    dot_response.on_hover_text(
        "Drag left/right to move the bend along the run, up/down to raise or lower the ground there",
    );
    None
}

fn edit_grading_control(
    ui: &mut egui::Ui,
    control: &mut GradingControl,
    factor: f64,
    unit: &'static str,
    reference_cm: f64,
) {
    ui.label("Name");
    ui.text_edit_singleline(&mut control.name);
    ui.checkbox(&mut control.enabled, "Enabled");
    ui.label(RichText::new(control.kind.label()).strong());
    match &mut control.kind {
        GradingKind::GradeLimit { boundary } => edit_plan_points(ui, boundary, factor, unit),
        GradingKind::Pad {
            boundary,
            surface,
            excavate,
        } => {
            ui.checkbox(excavate, "Excavation display cutout");
            edit_plan_points(ui, boundary, factor, unit);
            match surface {
                GradeSurface::Flat { elevation } => {
                    edit_elevation(ui, "Flat elevation", elevation, factor, unit, reference_cm);
                }
                GradeSurface::Plane(plane) => {
                    edit_plan_point(ui, "Plane anchor", &mut plane.anchor, factor, unit);
                    edit_elevation(
                        ui,
                        "Anchor elevation",
                        &mut plane.anchor_elevation,
                        factor,
                        unit,
                        reference_cm,
                    );
                    let mut direction = plane.downhill_direction.to_degrees();
                    ui.horizontal(|ui| {
                        ui.label("Downhill direction");
                        if ui
                            .add(egui::DragValue::new(&mut direction).speed(0.5).suffix("°"))
                            .changed()
                        {
                            plane.downhill_direction = direction.to_radians();
                        }
                    });
                    let mut grade = plane.grade * 100.0;
                    ui.horizontal(|ui| {
                        ui.label("Grade");
                        if ui
                            .add(
                                egui::DragValue::new(&mut grade)
                                    .range(0.0..=10_000.0)
                                    .suffix("%"),
                            )
                            .changed()
                        {
                            plane.grade = grade / 100.0;
                        }
                    });
                }
            }
        }
        GradingKind::Contour { elevation, path } => {
            edit_elevation(
                ui,
                "Contour elevation",
                elevation,
                factor,
                unit,
                reference_cm,
            );
            edit_path(ui, path, factor, unit);
        }
        GradingKind::Path(path) => {
            edit_path(ui, &mut path.centerline, factor, unit);
            edit_profile(ui, &mut path.profile, factor, unit, reference_cm);
            let mut width = path.width / factor;
            ui.horizontal(|ui| {
                ui.label("Width");
                if ui
                    .add(
                        egui::DragValue::new(&mut width)
                            .range(0.0..=1_000_000.0)
                            .suffix(format!(" {unit}")),
                    )
                    .changed()
                {
                    path.width = width * factor;
                }
            });
            let mut crossfall = path.crossfall * 100.0;
            ui.horizontal(|ui| {
                ui.label("Crossfall");
                if ui
                    .add(egui::DragValue::new(&mut crossfall).suffix("%"))
                    .changed()
                {
                    path.crossfall = crossfall / 100.0;
                }
            });
        }
        GradingKind::Step(step) => {
            edit_path(ui, &mut step.path, factor, unit);
            edit_side(ui, "High side", &mut step.high_side);
            edit_profile(ui, &mut step.high, factor, unit, reference_cm);
            edit_profile(ui, &mut step.low, factor, unit, reference_cm);
            let mut width = step.width / factor;
            ui.horizontal(|ui| {
                ui.label("No-ground strip width");
                if ui
                    .add(
                        egui::DragValue::new(&mut width)
                            .range(0.001..=1_000_000.0)
                            .suffix(format!(" {unit}")),
                    )
                    .changed()
                {
                    step.width = width * factor;
                }
            });
        }
        GradingKind::RetainingWall(wall) => {
            edit_path(ui, &mut wall.path, factor, unit);
            edit_side(ui, "Retained side", &mut wall.retained_side);
            let mut thickness = wall.thickness / factor;
            ui.horizontal(|ui| {
                ui.label("Wall thickness");
                if ui
                    .add(
                        egui::DragValue::new(&mut thickness)
                            .range(0.001..=1_000_000.0)
                            .suffix(format!(" {unit}")),
                    )
                    .changed()
                {
                    wall.thickness = thickness * factor;
                }
            });
            ui.collapsing("Top profile", |ui| {
                edit_profile(ui, &mut wall.top, factor, unit, reference_cm)
            });
            ui.collapsing("Base profile", |ui| {
                edit_profile(ui, &mut wall.base, factor, unit, reference_cm)
            });
            ui.collapsing("High-ground profile", |ui| {
                edit_profile(ui, &mut wall.high_ground, factor, unit, reference_cm)
            });
            ui.collapsing("Low-ground profile", |ui| {
                edit_profile(ui, &mut wall.low_ground, factor, unit, reference_cm)
            });
            let mut has_cap = wall.cap.is_some();
            if ui.checkbox(&mut has_cap, "Wall cap").changed() {
                wall.cap = has_cap.then_some(WallCap {
                    width: wall.thickness + 5.0,
                    height: 5.0,
                });
            }
            if let Some(cap) = &mut wall.cap {
                edit_length(ui, "Cap width", &mut cap.width, factor, unit);
                edit_length(ui, "Cap height", &mut cap.height, factor, unit);
            }
            // Home Model colors are 0xRRGGBB; the top byte is not alpha.
            let [_, r, g, b] = wall.color.unwrap_or(0x8A_8178).to_be_bytes();
            let mut color = Color32::from_rgb(r, g, b);
            ui.horizontal(|ui| {
                ui.label("Wall color");
                if egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut color,
                    egui::color_picker::Alpha::Opaque,
                )
                .changed()
                {
                    wall.color = Some(u32::from_be_bytes([0, color.r(), color.g(), color.b()]));
                }
            });
        }
    }
}

fn edit_plan_points(
    ui: &mut egui::Ui,
    points: &mut Vec<PlanPoint>,
    factor: f64,
    unit: &'static str,
) {
    ui.collapsing(format!("Polygon vertices ({})", points.len()), |ui| {
        let mut remove = None;
        egui::Grid::new(ui.id().with("vertices"))
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                ui.label("#");
                ui.label(format!("X ({unit})"));
                ui.label(format!("Y ({unit})"));
                ui.label("");
                ui.end_row();
                for (index, point) in points.iter_mut().enumerate() {
                    let mut x = point.x / factor;
                    let mut y = point.y / factor;
                    ui.label((index + 1).to_string());
                    if ui.add(egui::DragValue::new(&mut x)).changed() {
                        point.x = x * factor;
                    }
                    if ui.add(egui::DragValue::new(&mut y)).changed() {
                        point.y = y * factor;
                    }
                    if ui.small_button("−").clicked() {
                        remove = Some(index);
                    }
                    ui.end_row();
                }
            });
        if let Some(index) = remove
            && points.len() > 3
        {
            points.remove(index);
        }
        if ui.button("+ Vertex").clicked() {
            let next = points.last().copied().unwrap_or_default();
            points.push(PlanPoint::new(next.x + 100.0, next.y));
        }
    });
}

fn edit_path(ui: &mut egui::Ui, path: &mut PlanPath, factor: f64, unit: &'static str) {
    ui.checkbox(&mut path.smooth, "Smooth plan path");
    ui.checkbox(&mut path.closed, "Closed path");
    edit_plan_points(ui, &mut path.points, factor, unit);
}

fn edit_profile(
    ui: &mut egui::Ui,
    profile: &mut Profile,
    factor: f64,
    unit: &'static str,
    reference_cm: f64,
) {
    egui::ComboBox::from_id_salt(ui.id().with("profile_interpolation"))
        .selected_text(match profile.interpolation {
            ProfileInterpolation::Linear => "Linear",
            ProfileInterpolation::Smooth => "Smooth",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut profile.interpolation,
                ProfileInterpolation::Linear,
                "Linear",
            );
            ui.selectable_value(
                &mut profile.interpolation,
                ProfileInterpolation::Smooth,
                "Smooth",
            );
        });
    let mut remove = None;
    egui::Grid::new(ui.id().with("profile_stations"))
        .num_columns(4)
        .show(ui, |ui| {
            ui.label("Station");
            ui.label("Relative elevation");
            ui.label("Absolute");
            ui.label("");
            ui.end_row();
            for (index, station) in profile.stations.iter_mut().enumerate() {
                let mut distance = station.station / factor;
                let mut elevation = station.elevation / factor;
                ui.add(
                    egui::DragValue::new(&mut distance)
                        .suffix(format!(" {unit}"))
                        .range(0.0..=1_000_000_000.0),
                );
                station.station = distance * factor;
                if ui
                    .add(
                        egui::DragValue::new(&mut elevation)
                            .suffix(format!(" {unit}"))
                            .speed(0.1),
                    )
                    .changed()
                {
                    station.elevation = elevation * factor;
                }
                ui.label(format!(
                    "{:.3} m",
                    (station.elevation + reference_cm) / 100.0
                ));
                if ui.small_button("−").clicked() {
                    remove = Some(index);
                }
                ui.end_row();
            }
        });
    if let Some(index) = remove
        && profile.stations.len() > 1
    {
        profile.stations.remove(index);
    }
    if ui.button("+ Profile station").clicked() {
        let last = profile.stations.last().copied().unwrap_or(ProfileStation {
            station: 0.0,
            elevation: 0.0,
        });
        profile.stations.push(ProfileStation {
            station: last.station + 100.0,
            elevation: last.elevation,
        });
    }
}

fn edit_plan_point(
    ui: &mut egui::Ui,
    label: &str,
    point: &mut PlanPoint,
    factor: f64,
    unit: &'static str,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut x = point.x / factor;
        let mut y = point.y / factor;
        if ui
            .add(
                egui::DragValue::new(&mut x)
                    .prefix("X ")
                    .suffix(format!(" {unit}")),
            )
            .changed()
        {
            point.x = x * factor;
        }
        if ui
            .add(
                egui::DragValue::new(&mut y)
                    .prefix("Y ")
                    .suffix(format!(" {unit}")),
            )
            .changed()
        {
            point.y = y * factor;
        }
    });
}

fn edit_elevation(
    ui: &mut egui::Ui,
    label: &str,
    elevation: &mut f64,
    factor: f64,
    unit: &'static str,
    reference_cm: f64,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut relative = *elevation / factor;
        if ui
            .add(
                egui::DragValue::new(&mut relative)
                    .speed(0.1)
                    .suffix(format!(" {unit} relative")),
            )
            .changed()
        {
            *elevation = relative * factor;
        }
        let mut absolute_m = (*elevation + reference_cm) / 100.0;
        if ui
            .add(
                egui::DragValue::new(&mut absolute_m)
                    .speed(0.01)
                    .suffix(" m absolute"),
            )
            .changed()
        {
            *elevation = absolute_m * 100.0 - reference_cm;
        }
    });
}

fn edit_length(ui: &mut egui::Ui, label: &str, value: &mut f64, factor: f64, unit: &'static str) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut display = *value / factor;
        if ui
            .add(
                egui::DragValue::new(&mut display)
                    .range(0.0..=1_000_000.0)
                    .suffix(format!(" {unit}")),
            )
            .changed()
        {
            *value = display * factor;
        }
    });
}

fn edit_side(ui: &mut egui::Ui, label: &str, side: &mut Side) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.selectable_value(side, Side::Left, "Left");
        ui.selectable_value(side, Side::Right, "Right");
    });
}

fn show_control_derived(
    ui: &mut egui::Ui,
    control: &GradingControl,
    evaluation: &TerrainEvaluation,
    slope_unit: SlopeUnit,
    reference_cm: f64,
) {
    if let Some(path) = evaluation.paths.iter().find(|path| path.id == control.id) {
        ui.group(|ui| {
            ui.strong("Derived path grades");
            ui.label(format!(
                "Average: {}",
                format_grade(path.average_grade(), slope_unit)
            ));
            ui.label(format!(
                "Local: {}",
                path.local_grades()
                    .into_iter()
                    .map(|grade| format_grade(grade, slope_unit))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ));
            if let (Some(first), Some(last)) = (path.center_z.first(), path.center_z.last()) {
                ui.label(format!(
                    "Entry levels: {:.3} / {:.3} m absolute",
                    (first + reference_cm) / 100.0,
                    (last + reference_cm) / 100.0
                ));
            }
        });
    }
    if let Some(wall) = evaluation
        .retaining_walls
        .iter()
        .find(|wall| wall.id == control.id)
    {
        ui.group(|ui| {
            ui.strong("Derived retaining levels");
            let heights = wall.retained_heights();
            if let (Some(min), Some(max)) = (
                heights.iter().copied().reduce(f64::min),
                heights.iter().copied().reduce(f64::max),
            ) {
                ui.label(format!(
                    "Wall height: {:.3}…{:.3} m",
                    min / 100.0,
                    max / 100.0
                ));
            }
            if let (Some(top), Some(base)) = (wall.top.first(), wall.base.first()) {
                ui.label(format!(
                    "TW {:.3} m absolute · BW {:.3} m absolute",
                    (top + reference_cm) / 100.0,
                    (base + reference_cm) / 100.0
                ));
            }
        });
    }
}

fn target_label(target: TerrainTarget) -> &'static str {
    match target {
        TerrainTarget::Existing => "Existing",
        TerrainTarget::Proposed => "Proposed",
    }
}

fn overlay_label(overlay: AnalysisOverlay) -> &'static str {
    match overlay {
        AnalysisOverlay::None => "None",
        AnalysisOverlay::Slope => "Slope",
        AnalysisOverlay::Elevation => "Elevation",
        AnalysisOverlay::Flow => "Downhill arrows",
        AnalysisOverlay::CutFill => "Cut / Fill",
    }
}

fn slope_unit_label(unit: SlopeUnit) -> &'static str {
    match unit {
        SlopeUnit::Percent => "Percent",
        SlopeUnit::Degrees => "Degrees",
        SlopeUnit::RiseToRun => "Rise to run (1:n)",
    }
}

fn is_survey_source(kind: PlanItemKind) -> bool {
    matches!(
        kind,
        PlanItemKind::TerrainSurveyPoint
            | PlanItemKind::TerrainSurveyContour
            | PlanItemKind::TerrainSurveyBreakline
            | PlanItemKind::TerrainSurveyRegion
            | PlanItemKind::TerrainSurveyStep
            | PlanItemKind::TerrainReferenceLine
    )
}

fn is_sketch_source(kind: PlanItemKind) -> bool {
    matches!(
        kind,
        PlanItemKind::TerrainSketchPoint | PlanItemKind::TerrainSketchLink
    )
}

fn is_custom_terrain_source(kind: PlanItemKind) -> bool {
    kind == PlanItemKind::TerrainControl
        || is_survey_source(kind)
        || is_sketch_source(kind)
        || kind == PlanItemKind::SectionMarker
}

#[cfg(test)]
mod profile_drag_tests {
    use super::*;
    use sh3d_core::terrain::ElevationSketch;

    fn frame(
        ctx: &egui::Context,
        sketch: &mut ElevationSketch,
        events: Vec<egui::Event>,
    ) -> (Pos2, Option<(SketchBend, SketchEditPhase)>) {
        let mut edit = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(560.0, 300.0))),
                events,
                ..Default::default()
            },
            |ui| {
                dialog_theme::apply(ui);
                let link = &sketch.links[0];
                let view = LinkProfileView::new(sketch, link).unwrap();
                edit = paint_link_profile_editor(ui, &view, sketch, link, 100.0, "m");
            },
        );
        let dot = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.fill == Color32::WHITE => Some(circle.center),
                _ => None,
            })
            .expect("curve handle is painted");
        if let Some((bend, _)) = edit {
            sketch.links[0].bend = Some(bend);
        }
        (dot, edit)
    }

    #[test]
    fn terrain_curve_captures_press_and_movement_before_the_first_drag_frame() {
        let ctx = egui::Context::default();
        let mut sketch = ElevationSketch::default();
        sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        sketch.add_point(PlanPoint::new(400.0, 0.0), -150.0);
        let (dot, _) = frame(&ctx, &mut sketch, vec![]);
        let target = dot + Vec2::new(70.0, -45.0);
        let (_, edit) = frame(
            &ctx,
            &mut sketch,
            vec![
                egui::Event::PointerButton {
                    pos: dot,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerMoved(target),
            ],
        );
        let (bend, phase) = edit.expect("press and movement must capture the handle");
        assert!(bend.station > 0.5 && bend.elevation > -75.0);
        assert!(matches!(phase, SketchEditPhase::Dragging));
        let (_, edit) = frame(
            &ctx,
            &mut sketch,
            vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(matches!(edit.unwrap().1, SketchEditPhase::DragEnd));
    }

    #[test]
    fn terrain_curve_drag_accepts_a_complete_quick_gesture_in_one_frame() {
        let ctx = egui::Context::default();
        let mut sketch = ElevationSketch::default();
        sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        sketch.add_point(PlanPoint::new(400.0, 0.0), -150.0);
        let (dot, _) = frame(&ctx, &mut sketch, vec![]);
        let (_, click) = frame(
            &ctx,
            &mut sketch,
            vec![
                egui::Event::PointerMoved(dot),
                egui::Event::PointerButton {
                    pos: dot,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: dot,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(click.is_none(), "a click must not create a bend");
        let target = dot + Vec2::new(70.0, -45.0);
        let (_, edit) = frame(
            &ctx,
            &mut sketch,
            vec![
                egui::Event::PointerMoved(dot),
                egui::Event::PointerButton {
                    pos: dot,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerMoved(target),
                egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (bend, phase) = edit.expect("a quick drag must not be dropped");
        assert!(bend.station > 0.5 && bend.elevation > -75.0);
        assert!(matches!(phase, SketchEditPhase::DragEnd));
    }

    #[test]
    fn curve_drag_keeps_its_scale_and_follows_the_pointer_above_the_end_heights() {
        let ctx = egui::Context::default();
        let mut sketch = ElevationSketch::default();
        sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        sketch.add_point(PlanPoint::new(400.0, 0.0), 0.0);
        let (dot, _) = frame(&ctx, &mut sketch, vec![]);
        frame(
            &ctx,
            &mut sketch,
            vec![
                egui::Event::PointerMoved(dot),
                egui::Event::PointerButton {
                    pos: dot,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let first_pointer = dot - Vec2::new(0.0, 45.0);
        let (_, first) = frame(
            &ctx,
            &mut sketch,
            vec![egui::Event::PointerMoved(first_pointer)],
        );
        let first = first.expect("drag changes the bend").0;
        assert!(first.elevation > 0.0);
        let next_pointer = dot - Vec2::new(0.0, 60.0);
        let (painted, next) = frame(
            &ctx,
            &mut sketch,
            vec![egui::Event::PointerMoved(next_pointer)],
        );
        assert!(
            painted.distance(first_pointer) < 0.1,
            "handle jumped away from the pointer: {painted:?}"
        );
        let next = next.unwrap().0;
        assert!((next.elevation / first.elevation - 60.0 / 45.0).abs() < 1e-5);
        let (painted, stopped) = frame(
            &ctx,
            &mut sketch,
            vec![egui::Event::PointerButton {
                pos: next_pointer,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(painted.distance(next_pointer) < 0.1);
        assert!(matches!(stopped.unwrap().1, SketchEditPhase::DragEnd));
    }
}
