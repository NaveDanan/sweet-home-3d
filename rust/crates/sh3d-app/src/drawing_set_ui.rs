#![allow(dead_code)]

use super::*;

use sh3d_app::drawing_set_ui_helpers::{
    ensure_extension, safe_file_stem, scale_preset_label, sheet_reorder_target,
};
use sh3d_command::DrawingSetController;
use sh3d_core::{
    drawing::{
        DrawingLayers, DrawingSheet, DrawingView, DrawingViewKind, GroundSampling, HiddenLineStyle,
        PaperSize, SheetViewport, TitleBlock,
    },
    terrain::{GradingKind, PlanPoint, Side},
};
use sh3d_export::{
    DrawingSetPdfOptions, PdfOptions, ViewSvgOptions, default_drawing_set, drawing_sheet_layout,
    export_drawing_set_pdf, export_view_svg_with_options,
};
use sh3d_render::{
    Color as PlanColor, DrawPrimitive, PrimitiveGeometry,
    drawing_view::{
        PrimitiveClass, ViewDrawing, ViewFill, ViewPrimitive, drawing_view_geometry,
        drawing_view_geometry_with_unit,
    },
};

const STATE_ID: &str = "drawing_set_ui_state";
const ACTUAL_PAPER_POINTS_PER_MM: f32 = 96.0 / 25.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DrawingSetTab {
    #[default]
    Views,
    Sheets,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum NewViewKind {
    #[default]
    SitePlan,
    FloorPlan,
    Elevation,
    Section,
    Profile,
    FurnitureSchedule,
    View3d,
}

impl NewViewKind {
    const ALL: [Self; 7] = [
        Self::SitePlan,
        Self::FloorPlan,
        Self::Elevation,
        Self::Section,
        Self::Profile,
        Self::FurnitureSchedule,
        Self::View3d,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::SitePlan => "Site plan",
            Self::FloorPlan => "Floor plan",
            Self::Elevation => "Elevation",
            Self::Section => "Section",
            Self::Profile => "Profile",
            Self::FurnitureSchedule => "Furniture schedule",
            Self::View3d => "3D view",
        }
    }
}

#[derive(Debug, Clone)]
struct DrawingSetUiState {
    open: bool,
    tab: DrawingSetTab,
    selected_view: Option<ObjectId>,
    view_draft: Option<DrawingView>,
    selected_sheet: Option<ObjectId>,
    sheet_draft: Option<DrawingSheet>,
    selected_viewport: Option<ObjectId>,
    title_block_draft: TitleBlock,
    new_view_kind: NewViewKind,
    actual_paper_size: bool,
    error: Option<String>,
    notice: Option<String>,
}

impl Default for DrawingSetUiState {
    fn default() -> Self {
        Self {
            open: false,
            tab: DrawingSetTab::Views,
            selected_view: None,
            view_draft: None,
            selected_sheet: None,
            sheet_draft: None,
            selected_viewport: None,
            title_block_draft: TitleBlock::default(),
            new_view_kind: NewViewKind::default(),
            actual_paper_size: false,
            error: None,
            notice: None,
        }
    }
}

impl DrawingSetUiState {
    fn synchronize(&mut self, home: &Home) {
        let Some(set) = &home.drawing_set else {
            self.selected_view = None;
            self.view_draft = None;
            self.selected_sheet = None;
            self.sheet_draft = None;
            self.selected_viewport = None;
            self.title_block_draft = TitleBlock::default();
            return;
        };
        if self
            .selected_view
            .as_ref()
            .is_none_or(|id| set.view(id).is_none())
        {
            self.selected_view = set.views.first().map(|view| view.id.clone());
            self.view_draft = self
                .selected_view
                .as_ref()
                .and_then(|id| set.view(id))
                .cloned();
        }
        if self
            .selected_sheet
            .as_ref()
            .is_none_or(|id| !set.sheets.iter().any(|sheet| &sheet.id == id))
        {
            self.selected_sheet = set.sheets.first().map(|sheet| sheet.id.clone());
            self.sheet_draft = self
                .selected_sheet
                .as_ref()
                .and_then(|id| set.sheets.iter().find(|sheet| &sheet.id == id).cloned());
            self.selected_viewport = self
                .sheet_draft
                .as_ref()
                .and_then(|sheet| sheet.viewports.first())
                .map(|viewport| viewport.id.clone());
        }
    }

    fn select_view(&mut self, home: &Home, id: ObjectId) {
        self.selected_view = Some(id.clone());
        self.view_draft = home
            .drawing_set
            .as_ref()
            .and_then(|set| set.view(&id))
            .cloned();
        self.error = None;
    }

    fn select_sheet(&mut self, home: &Home, id: ObjectId) {
        self.selected_sheet = Some(id.clone());
        self.sheet_draft = home
            .drawing_set
            .as_ref()
            .and_then(|set| set.sheets.iter().find(|sheet| sheet.id == id))
            .cloned();
        self.selected_viewport = self
            .sheet_draft
            .as_ref()
            .and_then(|sheet| sheet.viewports.first())
            .map(|viewport| viewport.id.clone());
        self.error = None;
    }
}

enum DrawingSetAction {
    CreateDefault,
    AddView(DrawingView),
    UpdateView(DrawingView),
    DeleteView(ObjectId),
    AddSheet(DrawingSheet),
    UpdateSheet(DrawingSheet),
    DeleteSheet(ObjectId),
    MoveSheet { from: usize, to: usize },
    UpdateTitleBlock(TitleBlock),
    ExportAllPdf,
    ExportSheetPdf(ObjectId),
    ExportViewSvg(ObjectId),
}

impl SweetHome3dApp {
    pub(super) fn open_drawing_set_dialog(&mut self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            let state = data.get_temp_mut_or_default::<DrawingSetUiState>(egui::Id::new(STATE_ID));
            state.open = true;
            state.synchronize(&self.home);
            state.title_block_draft = self
                .home
                .drawing_set
                .as_ref()
                .map_or_else(TitleBlock::default, |set| set.title_block.clone());
            state.error = None;
        });
    }

    pub(super) fn show_drawing_set_dialog(&mut self, ctx: &egui::Context) {
        let state_id = egui::Id::new(STATE_ID);
        let mut state = ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<DrawingSetUiState>(state_id)
                .clone()
        });
        if !state.open {
            return;
        }
        state.synchronize(&self.home);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::new("drawing_length_unit"),
                self.shell.state().unit,
            );
        });
        let mut open = true;
        let mut close_clicked = false;
        let mut action = None;
        dialog_theme::window("Drawing Set")
            .id(egui::Id::new("drawing_set_dialog"))
            .open(&mut open)
            .resizable(true)
            .default_width(1080.0)
            .default_height(720.0)
            .min_size(Vec2::new(760.0, 520.0))
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut state.tab, DrawingSetTab::Views, "Views");
                    ui.selectable_value(&mut state.tab, DrawingSetTab::Sheets, "Sheets");
                    ui.selectable_value(&mut state.tab, DrawingSetTab::Preview, "Preview");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
                ui.separator();

                if self.home.drawing_set.is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(80.0);
                        ui.heading("No drawing set");
                        ui.label(
                            "Create coordinated plans, elevations, sections, profiles and sheets from the Home Model.",
                        );
                        if dialog_theme::primary_button(ui, "Create default drawing set").clicked() {
                            action = Some(DrawingSetAction::CreateDefault);
                        }
                    });
                } else {
                    match state.tab {
                        DrawingSetTab::Views => {
                            views_ui(ui, &self.home, &mut state, &mut action)
                        }
                        DrawingSetTab::Sheets => {
                            sheets_ui(ui, &self.home, &mut state, &mut action)
                        }
                        DrawingSetTab::Preview => {
                            preview_ui(
                                ui,
                                &self.home,
                                &mut state,
                                &mut action,
                                self.plan_unit_system(),
                            )
                        }
                    }
                }
                if let Some(error) = state.error.as_deref() {
                    ui.separator();
                    dialog_theme::error_label(ui, error);
                } else if let Some(notice) = state.notice.as_deref() {
                    ui.separator();
                    ui.colored_label(dialog_theme::palette().success_text, notice);
                }
            });
        if close_clicked {
            open = false;
        }
        state.open = open;
        if let Some(action) = action {
            self.apply_drawing_set_action(ctx, &mut state, action);
        }
        ctx.data_mut(|data| data.insert_temp(state_id, state));
    }

    fn apply_drawing_set_action(
        &mut self,
        ctx: &egui::Context,
        state: &mut DrawingSetUiState,
        action: DrawingSetAction,
    ) {
        state.error = None;
        state.notice = None;
        let refresh_title_block = matches!(&action, DrawingSetAction::CreateDefault);
        let result = match action {
            DrawingSetAction::CreateDefault => {
                let set = default_drawing_set(&self.home);
                DrawingSetController::apply(
                    &mut self.home,
                    &mut self.undo_history,
                    Some(set),
                    "Create Default Drawing Set",
                )
            }
            DrawingSetAction::AddView(view) => {
                let id = view.id.clone();
                let result =
                    DrawingSetController::add_view(&mut self.home, &mut self.undo_history, view);
                if result.is_ok() {
                    state.select_view(&self.home, id);
                }
                result
            }
            DrawingSetAction::UpdateView(view) => {
                let id = view.id.clone();
                let result =
                    DrawingSetController::update_view(&mut self.home, &mut self.undo_history, view);
                if result.is_ok() {
                    state.select_view(&self.home, id);
                }
                result
            }
            DrawingSetAction::DeleteView(id) => {
                let result =
                    DrawingSetController::remove_view(&mut self.home, &mut self.undo_history, &id);
                if result.is_ok() {
                    state.selected_view = None;
                    state.view_draft = None;
                }
                result
            }
            DrawingSetAction::AddSheet(sheet) => {
                let id = sheet.id.clone();
                let result =
                    DrawingSetController::add_sheet(&mut self.home, &mut self.undo_history, sheet);
                if result.is_ok() {
                    state.select_sheet(&self.home, id);
                }
                result
            }
            DrawingSetAction::UpdateSheet(sheet) => {
                let id = sheet.id.clone();
                let result = DrawingSetController::update_sheet(
                    &mut self.home,
                    &mut self.undo_history,
                    sheet,
                );
                if result.is_ok() {
                    state.select_sheet(&self.home, id);
                }
                result
            }
            DrawingSetAction::DeleteSheet(id) => {
                let result =
                    DrawingSetController::remove_sheet(&mut self.home, &mut self.undo_history, &id);
                if result.is_ok() {
                    state.selected_sheet = None;
                    state.sheet_draft = None;
                }
                result
            }
            DrawingSetAction::MoveSheet { from, to } => {
                DrawingSetController::move_sheet(&mut self.home, &mut self.undo_history, from, to)
            }
            DrawingSetAction::UpdateTitleBlock(title_block) => {
                let mut set = self.home.drawing_set.clone().unwrap_or_default();
                set.title_block = title_block;
                DrawingSetController::apply(
                    &mut self.home,
                    &mut self.undo_history,
                    Some(set),
                    "Edit Drawing Title Block",
                )
            }
            DrawingSetAction::ExportAllPdf => {
                self.export_drawing_set_pdf_dialog(state, None);
                return;
            }
            DrawingSetAction::ExportSheetPdf(id) => {
                self.export_drawing_set_pdf_dialog(state, Some(id));
                return;
            }
            DrawingSetAction::ExportViewSvg(id) => {
                self.export_drawing_view_svg_dialog(state, &id);
                return;
            }
        };
        match result {
            Ok(()) => {
                self.invalidate_plan_display_cache();
                self.finish_plan_property_edit("Drawing set updated");
                state.synchronize(&self.home);
                if refresh_title_block {
                    state.title_block_draft = self
                        .home
                        .drawing_set
                        .as_ref()
                        .map_or_else(TitleBlock::default, |set| set.title_block.clone());
                }
                state.notice = Some("Drawing set updated.".into());
                ctx.request_repaint();
            }
            Err(error) => state.error = Some(error),
        }
    }

    fn export_drawing_set_pdf_dialog(
        &mut self,
        state: &mut DrawingSetUiState,
        selected_sheet: Option<ObjectId>,
    ) {
        let snapshot = self.home.clone();
        let Some(mut set) = snapshot.drawing_set.clone() else {
            state.error = Some("Create a drawing set before exporting.".into());
            return;
        };
        if let Some(id) = selected_sheet.as_ref()
            && let Some(sheet) = set.sheets.iter_mut().find(|sheet| &sheet.id == id)
        {
            sheet.included = true;
        }
        let suggested = if let Some(id) = selected_sheet.as_ref() {
            set.sheets
                .iter()
                .find(|sheet| &sheet.id == id)
                .map(|sheet| format!("{}.pdf", safe_file_stem(&sheet.number)))
                .unwrap_or_else(|| "drawing-sheet.pdf".into())
        } else {
            let stem = snapshot
                .name
                .as_deref()
                .map(safe_file_stem)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "drawing-set".into());
            format!("{stem}-drawings.pdf")
        };
        let Some(mut path) = dialog_theme::owned_file_dialog()
            .set_title("Export Drawing Set PDF")
            .add_filter("PDF - Portable Document Format", &["pdf"])
            .set_file_name(suggested)
            .save_file()
        else {
            return;
        };
        ensure_extension(&mut path, "pdf");

        let needs_3d = set
            .views
            .iter()
            .any(|view| matches!(view.kind, DrawingViewKind::View3d));
        let view_3d = if needs_3d {
            self.render_drawing_set_3d_page().unwrap_or(None)
        } else {
            None
        };
        let now = chrono::Local::now();
        let options = DrawingSetPdfOptions {
            pdf: PdfOptions {
                title: set.title_block.project.clone(),
                author: set.title_block.author.clone(),
                creator: "Sweet Home 3D Rust".into(),
                home_presentation_name: snapshot.name.clone().unwrap_or_else(|| "Untitled".into()),
                home_file_name: self
                    .current_path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                date_text: now.format("%Y-%m-%d").to_string(),
                time_text: now.format("%H:%M").to_string(),
                furniture_length_format: self.pdf_units().furniture_lengths,
                ..PdfOptions::default()
            },
            drawing_unit: self.pdf_units().plan,
            view_3d,
        };
        let filter = selected_sheet.as_ref().map(std::slice::from_ref);
        match export_drawing_set_pdf(&snapshot, &set, filter, &options).and_then(|bytes| {
            std::fs::write(&path, bytes).map_err(|error| {
                sh3d_export::DrawingSetError::Pdf(sh3d_export::PdfError::Io(error))
            })
        }) {
            Ok(()) => {
                state.notice = Some(format!("Exported {}", path.display()));
                self.status = state.notice.clone().unwrap_or_default();
            }
            Err(error) => state.error = Some(format!("Can't export drawing set: {error}")),
        }
    }

    fn render_drawing_set_3d_page(&mut self) -> Result<Option<PdfRasterPage>, String> {
        let print = self.home.print.clone();
        if let Some(settings) = &mut self.home.print {
            settings.view_3d_printed = true;
        }
        let result = self.render_pdf_3d_page();
        self.home.print = print;
        result
    }

    fn export_drawing_view_svg_dialog(
        &mut self,
        state: &mut DrawingSetUiState,
        view_id: &ObjectId,
    ) {
        let snapshot = self.home.clone();
        let Some(set) = snapshot.drawing_set.as_ref() else {
            state.error = Some("Create a drawing set before exporting.".into());
            return;
        };
        let Some(view) = set.view(view_id) else {
            state.error = Some("The selected drawing view no longer exists.".into());
            return;
        };
        if let Err(error) = drawing_view_geometry(&snapshot, view) {
            state.error = Some(error);
            return;
        }
        let scale = set
            .sheets
            .iter()
            .flat_map(|sheet| &sheet.viewports)
            .find(|viewport| &viewport.view_id == view_id)
            .map_or(100.0, |viewport| viewport.scale);
        let Some(mut path) = dialog_theme::owned_file_dialog()
            .set_title("Export Drawing View SVG")
            .add_filter("Scalable Vector Graphics", &["svg"])
            .set_file_name(format!("{}.svg", safe_file_stem(&view.name)))
            .save_file()
        else {
            return;
        };
        ensure_extension(&mut path, "svg");
        match std::fs::write(
            &path,
            export_view_svg_with_options(
                &snapshot,
                view,
                scale,
                &ViewSvgOptions {
                    unit: self.pdf_units().plan,
                },
            ),
        ) {
            Ok(()) => {
                state.notice = Some(format!("Exported {}", path.display()));
                self.status = state.notice.clone().unwrap_or_default();
            }
            Err(error) => state.error = Some(format!("Can't export SVG: {error}")),
        }
    }
}

fn views_ui(
    ui: &mut egui::Ui,
    home: &Home,
    state: &mut DrawingSetUiState,
    action: &mut Option<DrawingSetAction>,
) {
    let set = home
        .drawing_set
        .as_ref()
        .expect("drawing set checked by caller");
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("drawing_new_view_kind")
            .selected_text(state.new_view_kind.label())
            .show_ui(ui, |ui| {
                for kind in NewViewKind::ALL {
                    ui.selectable_value(&mut state.new_view_kind, kind, kind.label());
                }
            });
        let new_view = default_new_view(home, state.new_view_kind);
        if ui
            .add_enabled(new_view.is_some(), egui::Button::new("Add view"))
            .on_hover_text("Add this saved model-derived view as one undoable edit")
            .clicked()
        {
            *action = new_view.map(DrawingSetAction::AddView);
        }
        ui.separator();
        if ui
            .add_enabled(
                state.selected_view.is_some(),
                egui::Button::new("Export view SVG…"),
            )
            .clicked()
            && let Some(id) = state.selected_view.clone()
        {
            *action = Some(DrawingSetAction::ExportViewSvg(id));
        }
    });
    ui.separator();
    ui.columns(2, |columns| {
        columns[0].set_min_width(245.0);
        columns[0].heading("Saved views");
        egui::ScrollArea::vertical()
            .id_salt("drawing_views_list")
            .show(&mut columns[0], |ui| {
                for view in &set.views {
                    let broken = drawing_view_geometry(home, view)
                        .map(|drawing| !drawing.warnings.is_empty())
                        .unwrap_or(true);
                    let label = format!(
                        "{}{}  ·  {}",
                        if broken { "⚠ " } else { "" },
                        view.name,
                        view.kind.label()
                    );
                    if ui
                        .selectable_label(state.selected_view.as_ref() == Some(&view.id), label)
                        .on_hover_text(if broken {
                            "This view has an invalid source or broken annotation reference"
                        } else {
                            "Edit this saved view"
                        })
                        .clicked()
                    {
                        state.select_view(home, view.id.clone());
                    }
                }
            });
        columns[1].heading("View properties");
        if let Some(draft) = &mut state.view_draft {
            view_editor(&mut columns[1], home, draft);
            columns[1].separator();
            columns[1].horizontal(|ui| {
                let original = set.view(&draft.id);
                if ui
                    .add_enabled(
                        original.is_some_and(|view| view != draft),
                        egui::Button::new("Apply"),
                    )
                    .on_hover_text("Save the view changes as one undoable edit")
                    .clicked()
                {
                    *action = Some(DrawingSetAction::UpdateView(draft.clone()));
                }
                if ui.button("Revert").clicked()
                    && let Some(original) = original
                {
                    *draft = original.clone();
                }
                if ui.button("Delete view").clicked() {
                    *action = Some(DrawingSetAction::DeleteView(draft.id.clone()));
                }
            });
        } else {
            columns[1].label("Select a view to edit.");
        }
    });
}

fn view_editor(ui: &mut egui::Ui, home: &Home, view: &mut DrawingView) {
    egui::Grid::new("drawing_view_properties")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut view.name);
            ui.end_row();
            match &mut view.kind {
                DrawingViewKind::FloorPlan { level_id } => {
                    ui.label("Level");
                    level_combo(ui, home, level_id);
                    ui.end_row();
                }
                DrawingViewKind::SitePlan => {
                    ui.label("Source");
                    ui.label("All Site and terrain geometry");
                    ui.end_row();
                }
                DrawingViewKind::Elevation {
                    facing,
                    ground,
                    depth_cm,
                } => {
                    ui.label("Facing");
                    ui.horizontal(|ui| {
                        let north = f64::from(home.compass.north_direction);
                        for (label, angle) in [
                            ("N", north + std::f64::consts::FRAC_PI_2),
                            ("E", north + std::f64::consts::PI),
                            ("S", north - std::f64::consts::FRAC_PI_2),
                            ("W", north),
                        ] {
                            if ui
                                .button(label)
                                .on_hover_text(format!("{label} elevation preset"))
                                .clicked()
                            {
                                *facing = angle;
                            }
                        }
                        let mut degrees = facing.to_degrees();
                        if ui
                            .add(egui::DragValue::new(&mut degrees).speed(1.0).suffix("°"))
                            .on_hover_text("Custom orthographic facing direction")
                            .changed()
                        {
                            *facing = degrees.to_radians();
                        }
                    });
                    ui.end_row();
                    ui.label("View depth");
                    length_drag(ui, depth_cm, home, true);
                    ui.end_row();
                    ui.label("Ground sample");
                    ground_sampling_editor(ui, home, ground);
                    ui.end_row();
                }
                DrawingViewKind::Section {
                    identifier,
                    start,
                    end,
                    look,
                    depth_cm,
                } => {
                    ui.label("Identifier");
                    ui.text_edit_singleline(identifier);
                    ui.end_row();
                    ui.label("Start X / Y");
                    point_editor(ui, start, home);
                    ui.end_row();
                    ui.label("End X / Y");
                    point_editor(ui, end, home);
                    ui.end_row();
                    ui.label("Look side");
                    ui.horizontal(|ui| {
                        ui.radio_value(look, Side::Left, "Left");
                        ui.radio_value(look, Side::Right, "Right");
                    });
                    ui.end_row();
                    ui.label("View depth");
                    length_drag(ui, depth_cm, home, true);
                    ui.end_row();
                    ui.label("");
                    ui.small("Section endpoints may also be dragged in the plan.");
                    ui.end_row();
                }
                DrawingViewKind::Profile { control_id } => {
                    ui.label("Grade control");
                    control_combo(ui, home, control_id);
                    ui.end_row();
                    ui.label("Vertical scale");
                    ui.label("1:1 (no vertical exaggeration)");
                    ui.end_row();
                }
                DrawingViewKind::FurnitureSchedule => {
                    ui.label("Content");
                    ui.label("Current furniture schedule columns and rows");
                    ui.end_row();
                }
                DrawingViewKind::View3d => {
                    ui.label("Content");
                    ui.label("Frozen 3D raster captured during PDF export");
                    ui.end_row();
                }
            }
        });
    ui.separator();
    ui.strong("Visible layers");
    layer_editor(ui, &mut view.layers);
}

fn layer_editor(ui: &mut egui::Ui, layers: &mut DrawingLayers) {
    // Derive the column count from the width we are given rather than from
    // where the previous checkbox ended up: a Grid sizes its columns from the
    // previous frame, so a position-based wrap oscillates between layouts.
    let columns = ((ui.available_width() / 170.0).floor() as usize).clamp(1, 3);
    egui::Grid::new("drawing_view_layers")
        .num_columns(columns)
        .spacing([12.0, 3.0])
        .show(ui, |ui| {
            let toggles = [
                ("Building", &mut layers.building),
                ("Existing ground", &mut layers.existing_ground),
                ("Proposed ground", &mut layers.proposed_ground),
                ("Existing contours", &mut layers.existing_contours),
                ("Proposed contours", &mut layers.proposed_contours),
                ("Spot elevations", &mut layers.spot_elevations),
                ("Grade arrows", &mut layers.grade_arrows),
                ("Grade limits", &mut layers.grade_limits),
                ("Retaining walls", &mut layers.retaining_walls),
                ("Paths", &mut layers.paths),
                ("Survey", &mut layers.survey),
                ("Annotations", &mut layers.annotations),
                ("Dimensions", &mut layers.dimensions),
                ("Cut / fill", &mut layers.cut_fill),
            ];
            let count = toggles.len();
            for (index, (label, value)) in toggles.into_iter().enumerate() {
                ui.checkbox(value, label);
                if (index + 1) % columns == 0 || index + 1 == count {
                    ui.end_row();
                }
            }
            ui.label("Hidden lines");
            egui::ComboBox::from_id_salt("drawing_hidden_lines")
                .selected_text(match layers.hidden_lines {
                    HiddenLineStyle::Suppress => "Suppress",
                    HiddenLineStyle::Dashed => "Dashed",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut layers.hidden_lines,
                        HiddenLineStyle::Suppress,
                        "Suppress",
                    );
                    ui.selectable_value(
                        &mut layers.hidden_lines,
                        HiddenLineStyle::Dashed,
                        "Dashed",
                    );
                });
            ui.end_row();
        });
}

fn sheets_ui(
    ui: &mut egui::Ui,
    home: &Home,
    state: &mut DrawingSetUiState,
    action: &mut Option<DrawingSetAction>,
) {
    let set = home
        .drawing_set
        .as_ref()
        .expect("drawing set checked by caller");
    ui.horizontal(|ui| {
        if ui.button("Add sheet").clicked() {
            *action = Some(DrawingSetAction::AddSheet(default_sheet(
                set.sheets.len() + 1,
            )));
        }
        if ui
            .add_enabled(
                state.selected_sheet.is_some(),
                egui::Button::new("Export selected sheet PDF…"),
            )
            .clicked()
            && let Some(id) = state.selected_sheet.clone()
        {
            *action = Some(DrawingSetAction::ExportSheetPdf(id));
        }
        if ui.button("Export PDF (all included sheets)…").clicked() {
            *action = Some(DrawingSetAction::ExportAllPdf);
        }
    });
    ui.separator();
    ui.columns(2, |columns| {
        columns[0].set_min_width(250.0);
        columns[0].heading("Sheet order");
        egui::ScrollArea::vertical()
            .max_height(230.0)
            .show(&mut columns[0], |ui| {
                for (index, sheet) in set.sheets.iter().enumerate() {
                    let broken = sheet
                        .viewports
                        .iter()
                        .any(|viewport| set.view(&viewport.view_id).is_none());
                    let label = format!(
                        "{}{}  {}{}",
                        if broken { "⚠ " } else { "" },
                        sheet.number,
                        sheet.title,
                        if sheet.included { "" } else { " (excluded)" }
                    );
                    if ui
                        .selectable_label(state.selected_sheet.as_ref() == Some(&sheet.id), label)
                        .clicked()
                    {
                        state.select_sheet(home, sheet.id.clone());
                    }
                    if state.selected_sheet.as_ref() == Some(&sheet.id) {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(index > 0, egui::Button::new("↑"))
                                .on_hover_text("Move selected sheet up")
                                .clicked()
                                && let Some(to) = sheet_reorder_target(index, set.sheets.len(), -1)
                            {
                                *action = Some(DrawingSetAction::MoveSheet { from: index, to });
                            }
                            if ui
                                .add_enabled(index + 1 < set.sheets.len(), egui::Button::new("↓"))
                                .on_hover_text("Move selected sheet down")
                                .clicked()
                                && let Some(to) = sheet_reorder_target(index, set.sheets.len(), 1)
                            {
                                *action = Some(DrawingSetAction::MoveSheet { from: index, to });
                            }
                        });
                    }
                }
            });
        columns[0].separator();
        columns[0].strong("Title block");
        title_block_editor(&mut columns[0], &mut state.title_block_draft);
        if columns[0]
            .add_enabled(
                state.title_block_draft != set.title_block,
                egui::Button::new("Apply title block"),
            )
            .clicked()
        {
            *action = Some(DrawingSetAction::UpdateTitleBlock(
                state.title_block_draft.clone(),
            ));
        }

        columns[1].heading("Sheet properties");
        if let Some(draft) = &mut state.sheet_draft {
            sheet_editor(&mut columns[1], set, draft, &mut state.selected_viewport);
            columns[1].separator();
            columns[1].horizontal(|ui| {
                let original = set.sheets.iter().find(|sheet| sheet.id == draft.id);
                if ui
                    .add_enabled(
                        original.is_some_and(|sheet| sheet != draft),
                        egui::Button::new("Apply sheet"),
                    )
                    .on_hover_text("Save sheet and viewport changes as one undoable edit")
                    .clicked()
                {
                    *action = Some(DrawingSetAction::UpdateSheet(draft.clone()));
                }
                if ui.button("Revert").clicked()
                    && let Some(original) = original
                {
                    *draft = original.clone();
                }
                if ui.button("Delete sheet").clicked() {
                    *action = Some(DrawingSetAction::DeleteSheet(draft.id.clone()));
                }
            });
        } else {
            columns[1].label("Select a sheet to edit.");
        }
    });
}

fn title_block_editor(ui: &mut egui::Ui, title: &mut TitleBlock) {
    egui::Grid::new("drawing_title_block")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            for (label, value) in [
                ("Project", &mut title.project),
                ("Author", &mut title.author),
                ("Client", &mut title.client),
                ("Notes", &mut title.notes),
            ] {
                ui.label(label);
                ui.text_edit_singleline(value);
                ui.end_row();
            }
        });
}

fn sheet_editor(
    ui: &mut egui::Ui,
    set: &sh3d_core::drawing::DrawingSet,
    sheet: &mut DrawingSheet,
    selected_viewport: &mut Option<ObjectId>,
) {
    egui::Grid::new("drawing_sheet_properties")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for (label, value) in [
                ("Number", &mut sheet.number),
                ("Title", &mut sheet.title),
                ("Revision", &mut sheet.revision),
                ("Date", &mut sheet.date),
            ] {
                ui.label(label);
                ui.text_edit_singleline(value);
                ui.end_row();
            }
            ui.label("Paper");
            paper_editor(ui, &mut sheet.paper);
            ui.end_row();
            ui.label("Orientation");
            ui.horizontal(|ui| {
                ui.radio_value(&mut sheet.landscape, false, "Portrait");
                ui.radio_value(&mut sheet.landscape, true, "Landscape");
            });
            ui.end_row();
            ui.label("Margin");
            ui.add(
                egui::DragValue::new(&mut sheet.margin_mm)
                    .range(0.0..=100.0)
                    .suffix(" mm"),
            );
            ui.end_row();
            ui.label("Export");
            ui.checkbox(&mut sheet.included, "Include this sheet");
            ui.end_row();
        });
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Viewports");
        if ui
            .add_enabled(!set.views.is_empty(), egui::Button::new("Add viewport"))
            .clicked()
            && let Some(view) = set.views.first()
        {
            let viewport = SheetViewport {
                id: ObjectId::generated("viewport"),
                view_id: view.id.clone(),
                scale: 100.0,
                position_mm: [15.0, 15.0],
                size_mm: [180.0, 110.0],
                center: None,
                show_title: true,
            };
            *selected_viewport = Some(viewport.id.clone());
            sheet.viewports.push(viewport);
        }
    });
    ui.horizontal_wrapped(|ui| {
        for viewport in &sheet.viewports {
            let name = set
                .view(&viewport.view_id)
                .map_or("⚠ Missing view", |view| view.name.as_str());
            if ui
                .selectable_label(selected_viewport.as_ref() == Some(&viewport.id), name)
                .clicked()
            {
                *selected_viewport = Some(viewport.id.clone());
            }
        }
    });
    let selected = selected_viewport.as_ref().and_then(|id| {
        sheet
            .viewports
            .iter()
            .position(|viewport| &viewport.id == id)
    });
    if let Some(index) = selected {
        let viewport = &mut sheet.viewports[index];
        egui::Grid::new("drawing_viewport_properties")
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                ui.label("View");
                egui::ComboBox::from_id_salt("drawing_viewport_view")
                    .selected_text(
                        set.view(&viewport.view_id)
                            .map_or("Missing view", |view| view.name.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        for view in &set.views {
                            ui.selectable_value(&mut viewport.view_id, view.id.clone(), &view.name);
                        }
                    });
                ui.end_row();
                ui.label("Scale");
                scale_editor(ui, &mut viewport.scale);
                ui.end_row();
                let mut position_x = viewport.position_mm[0];
                let mut position_y = viewport.position_mm[1];
                let mut width = viewport.size_mm[0];
                let mut height = viewport.size_mm[1];
                for (label, value) in [
                    ("Position X", &mut position_x),
                    ("Position Y", &mut position_y),
                    ("Width", &mut width),
                    ("Height", &mut height),
                ] {
                    ui.label(label);
                    ui.add(egui::DragValue::new(value).speed(1.0).suffix(" mm"));
                    ui.end_row();
                }
                viewport.position_mm = [position_x, position_y];
                viewport.size_mm = [width, height];
                ui.label("Centre");
                let mut custom = viewport.center.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut custom, "Custom").changed() {
                        viewport.center = custom.then_some([0.0, 0.0]);
                    }
                    if let Some(center) = &mut viewport.center {
                        ui.add(egui::DragValue::new(&mut center[0]).prefix("X "));
                        ui.add(egui::DragValue::new(&mut center[1]).prefix("Y "));
                    } else {
                        ui.label("Auto from drawing bounds");
                    }
                });
                ui.end_row();
                ui.label("Caption");
                ui.checkbox(&mut viewport.show_title, "Show view title and scale");
                ui.end_row();
            });
        if ui.button("Remove viewport").clicked() {
            sheet.viewports.remove(index);
            *selected_viewport = sheet.viewports.first().map(|viewport| viewport.id.clone());
        }
    }
}

fn preview_ui(
    ui: &mut egui::Ui,
    home: &Home,
    state: &mut DrawingSetUiState,
    action: &mut Option<DrawingSetAction>,
    unit: LengthUnitSystem,
) {
    let set = home
        .drawing_set
        .as_ref()
        .expect("drawing set checked by caller");
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("drawing_preview_sheet")
            .selected_text(
                state
                    .selected_sheet
                    .as_ref()
                    .and_then(|id| set.sheets.iter().find(|sheet| &sheet.id == id))
                    .map_or("Choose sheet", |sheet| sheet.number.as_str()),
            )
            .show_ui(ui, |ui| {
                for sheet in &set.sheets {
                    if ui
                        .selectable_label(
                            state.selected_sheet.as_ref() == Some(&sheet.id),
                            format!("{} — {}", sheet.number, sheet.title),
                        )
                        .clicked()
                    {
                        state.select_sheet(home, sheet.id.clone());
                    }
                }
            });
        ui.checkbox(&mut state.actual_paper_size, "100% actual paper size")
            .on_hover_text("Use 96 screen pixels per inch; otherwise fit the whole sheet");
        if ui
            .add_enabled(
                state.selected_sheet.is_some(),
                egui::Button::new("Export selected sheet PDF…"),
            )
            .clicked()
            && let Some(id) = state.selected_sheet.clone()
        {
            *action = Some(DrawingSetAction::ExportSheetPdf(id));
        }
        if ui.button("Export PDF (all included sheets)…").clicked() {
            *action = Some(DrawingSetAction::ExportAllPdf);
        }
    });
    ui.separator();
    let Some(sheet) = state
        .selected_sheet
        .as_ref()
        .and_then(|id| set.sheets.iter().find(|sheet| &sheet.id == id))
    else {
        ui.label("Select a sheet to preview.");
        return;
    };
    if let Err(error) = paint_sheet_preview(ui, home, set, sheet, state.actual_paper_size, unit) {
        state.error = Some(error);
    }
}

fn paint_sheet_preview(
    ui: &mut egui::Ui,
    home: &Home,
    set: &sh3d_core::drawing::DrawingSet,
    sheet: &DrawingSheet,
    actual_size: bool,
    unit: LengthUnitSystem,
) -> Result<(), String> {
    let layout = drawing_sheet_layout(sheet).map_err(|error| error.to_string())?;
    let available = ui.available_size().max(Vec2::new(200.0, 160.0));
    let scale = if actual_size {
        ACTUAL_PAPER_POINTS_PER_MM
    } else {
        ((available.x - 24.0) / layout.size_mm[0] as f32)
            .min((available.y - 24.0) / layout.size_mm[1] as f32)
            .max(0.1)
    };
    egui::ScrollArea::both()
        .id_salt("drawing_sheet_preview_scroll")
        .show(ui, |ui| {
            let size = Vec2::new(
                layout.size_mm[0] as f32 * scale,
                layout.size_mm[1] as f32 * scale,
            );
            let (sheet_rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter_at(sheet_rect);
            painter.rect_filled(sheet_rect, 1.0, Color32::WHITE);
            painter.rect_stroke(
                sheet_rect,
                1.0,
                Stroke::new(1.0, Color32::from_gray(70)),
                StrokeKind::Inside,
            );
            let to_screen = |point: [f64; 2]| {
                Pos2::new(
                    sheet_rect.left() + point[0] as f32 * scale,
                    sheet_rect.top() + point[1] as f32 * scale,
                )
            };
            let margin = layout.margin_mm as f32 * scale;
            painter.rect_stroke(
                sheet_rect.shrink(margin),
                0.0,
                Stroke::new((0.35 * scale).max(0.5), Color32::BLACK),
                StrokeKind::Inside,
            );
            for (viewport, viewport_layout) in sheet.viewports.iter().zip(&layout.viewports) {
                let [x, y, width, height] = viewport_layout.frame_mm;
                let frame = Rect::from_min_size(
                    to_screen([x, y]),
                    Vec2::new(width as f32 * scale, height as f32 * scale),
                );
                painter.rect_filled(frame, 0.0, Color32::WHITE);
                let clipped = painter.with_clip_rect(frame);
                match set.view(&viewport.view_id) {
                    None => {
                        clipped.text(
                            frame.center(),
                            Align2::CENTER_CENTER,
                            "⚠ Missing view",
                            FontId::proportional(12.0),
                            Color32::RED,
                        );
                    }
                    Some(view)
                        if matches!(
                            view.kind,
                            DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
                        ) =>
                    {
                        clipped.text(
                            frame.center(),
                            Align2::CENTER_CENTER,
                            if matches!(view.kind, DrawingViewKind::FurnitureSchedule) {
                                "Furniture schedule\n(vector table generated at export)"
                            } else {
                                "3D presentation\n(frozen image captured at export)"
                            },
                            FontId::proportional(12.0),
                            Color32::from_gray(90),
                        );
                    }
                    Some(view) => match drawing_view_geometry_with_unit(home, view, unit) {
                        Ok(drawing) => {
                            paint_view_drawing(&clipped, frame, viewport, view, &drawing, scale)
                        }
                        Err(error) => {
                            clipped.text(
                                frame.center(),
                                Align2::CENTER_CENTER,
                                error,
                                FontId::proportional(11.0),
                                Color32::RED,
                            );
                        }
                    },
                };
                painter.rect_stroke(
                    frame,
                    0.0,
                    Stroke::new((0.18 * scale).max(0.5), Color32::BLACK),
                    StrokeKind::Inside,
                );
                if viewport.show_title {
                    let title = set
                        .view(&viewport.view_id)
                        .map_or("Missing view".to_owned(), |view| {
                            format!("{}  —  1:{:.0}", view.name, viewport.scale)
                        });
                    painter.text(
                        to_screen([x, viewport_layout.title_baseline_mm]),
                        Align2::LEFT_BOTTOM,
                        title,
                        FontId::proportional((2.8 * scale).clamp(7.0, 14.0)),
                        Color32::BLACK,
                    );
                }
            }
            let [x, y, width, height] = layout.title_block_mm;
            let title_rect = Rect::from_min_size(
                to_screen([x, y]),
                Vec2::new(width as f32 * scale, height as f32 * scale),
            );
            painter.rect_stroke(
                title_rect,
                0.0,
                Stroke::new((0.18 * scale).max(0.5), Color32::BLACK),
                StrokeKind::Inside,
            );
            painter.text(
                title_rect.left_top() + Vec2::splat(2.0 * scale),
                Align2::LEFT_TOP,
                format!(
                    "{}\n{}\nCLIENT {}\n{}  REV {}",
                    set.title_block.project,
                    sheet.title,
                    set.title_block.client,
                    sheet.number,
                    sheet.revision
                ),
                FontId::proportional((2.5 * scale).clamp(7.0, 13.0)),
                Color32::BLACK,
            );
        });
    Ok(())
}

fn paint_view_drawing(
    painter: &egui::Painter,
    frame: Rect,
    viewport: &SheetViewport,
    view: &DrawingView,
    drawing: &ViewDrawing,
    sheet_scale: f32,
) {
    let center = viewport.center.unwrap_or([
        (drawing.bounds.min[0] + drawing.bounds.max[0]) * 0.5,
        (drawing.bounds.min[1] + drawing.bounds.max[1]) * 0.5,
    ]);
    let model_to_mm = 10.0 / viewport.scale;
    let plan = matches!(
        view.kind,
        DrawingViewKind::FloorPlan { .. } | DrawingViewKind::SitePlan
    );
    let map = |point: [f64; 2]| {
        let x_mm = (point[0] - center[0]) * model_to_mm;
        let y_mm = (point[1] - center[1]) * model_to_mm * if plan { 1.0 } else { -1.0 };
        Pos2::new(
            frame.center().x + x_mm as f32 * sheet_scale,
            frame.center().y + y_mm as f32 * sheet_scale,
        )
    };
    if let Some(plan) = &drawing.plan {
        for primitive in plan.primitives() {
            paint_plan_primitive(painter, primitive, viewport.scale, sheet_scale, map);
        }
    }
    for primitive in &drawing.primitives {
        match primitive {
            ViewPrimitive::Text {
                position_cm,
                text,
                size_mm,
                offset_mm,
                ..
            } => {
                let position = map(*position_cm)
                    + Vec2::new(
                        offset_mm[0] as f32 * sheet_scale,
                        -offset_mm[1] as f32 * sheet_scale,
                    );
                painter.text(
                    position,
                    Align2::LEFT_BOTTOM,
                    text,
                    FontId::proportional((*size_mm as f32 * sheet_scale).clamp(6.0, 24.0)),
                    Color32::BLACK,
                );
            }
            ViewPrimitive::Polyline {
                points_cm,
                closed,
                class,
                fill,
            } => {
                let points = points_cm
                    .iter()
                    .map(|point| map(*point))
                    .collect::<Vec<_>>();
                if points.len() < 2 {
                    continue;
                }
                let fill_color = match fill {
                    Some(ViewFill::CutPoche) => Color32::from_gray(55),
                    Some(ViewFill::EarthHatch) => Color32::from_gray(235),
                    Some(ViewFill::WhiteMask) => Color32::WHITE,
                    None => Color32::TRANSPARENT,
                };
                let width_mm = match class {
                    PrimitiveClass::Cut => 0.70,
                    PrimitiveClass::Visible => 0.35,
                    PrimitiveClass::Hidden | PrimitiveClass::GroundExisting => 0.25,
                    PrimitiveClass::GroundProposed => 0.50,
                    PrimitiveClass::Background
                    | PrimitiveClass::Dimension
                    | PrimitiveClass::Annotation => 0.18,
                };
                let stroke = Stroke::new((width_mm * sheet_scale).max(0.5), Color32::BLACK);
                let stroke = if *fill == Some(ViewFill::EarthHatch) {
                    Stroke::NONE
                } else {
                    stroke
                };
                if *closed {
                    painter.add(egui::Shape::convex_polygon(points, fill_color, stroke));
                } else if matches!(
                    class,
                    PrimitiveClass::Hidden | PrimitiveClass::GroundExisting
                ) {
                    painter.add(egui::Shape::dashed_line(
                        &points,
                        stroke,
                        3.0 * sheet_scale,
                        1.5 * sheet_scale,
                    ));
                } else {
                    painter.add(egui::Shape::line(points, stroke));
                }
            }
        }
    }
}

fn paint_plan_primitive(
    painter: &egui::Painter,
    primitive: &DrawPrimitive,
    viewport_scale: f64,
    sheet_scale: f32,
    map: impl Fn([f64; 2]) -> Pos2,
) {
    let fill = primitive
        .style
        .fill
        .map(plan_color)
        .unwrap_or(Color32::TRANSPARENT);
    let stroke = primitive
        .style
        .stroke
        .as_ref()
        .map_or(Stroke::NONE, |stroke| {
            Stroke::new(
                (stroke.width_cm * 10.0 / viewport_scale as f32 * sheet_scale).max(0.35),
                plan_color(stroke.color),
            )
        });
    let dash = primitive.style.stroke.as_ref().and_then(|stroke| {
        let on = *stroke.dash_pattern_cm.first()?;
        let off = *stroke.dash_pattern_cm.get(1).unwrap_or(&on);
        Some((
            on * 10.0 / viewport_scale as f32 * sheet_scale,
            off * 10.0 / viewport_scale as f32 * sheet_scale,
        ))
    });
    let point = |point: glam::Vec2| map([f64::from(point.x), f64::from(point.y)]);
    match &primitive.geometry {
        PrimitiveGeometry::Line { from_cm, to_cm } => {
            let points = [point(*from_cm), point(*to_cm)];
            if let Some((on, off)) = dash {
                painter.add(egui::Shape::dashed_line(&points, stroke, on, off));
            } else {
                painter.line_segment(points, stroke);
            }
        }
        PrimitiveGeometry::Polyline { points_cm, closed } => {
            let points = points_cm
                .iter()
                .map(|point_cm| point(*point_cm))
                .collect::<Vec<_>>();
            if *closed {
                painter.add(egui::Shape::convex_polygon(points, fill, stroke));
            } else if let Some((on, off)) = dash {
                painter.add(egui::Shape::dashed_line(&points, stroke, on, off));
            } else {
                painter.add(egui::Shape::line(points, stroke));
            }
        }
        PrimitiveGeometry::Polygon { points_cm } => {
            let points = points_cm
                .iter()
                .map(|point_cm| point(*point_cm))
                .collect::<Vec<_>>();
            painter.add(egui::Shape::convex_polygon(points, fill, stroke));
        }
        PrimitiveGeometry::Circle {
            center_cm,
            radius_cm,
        } => {
            let center = point(*center_cm);
            let radius = radius_cm * 10.0 / viewport_scale as f32 * sheet_scale;
            painter.circle(center, radius, fill, stroke);
        }
        PrimitiveGeometry::Text {
            position_cm, value, ..
        } => {
            if let Some(style) = &primitive.style.text {
                painter.text(
                    point(*position_cm),
                    Align2::CENTER_CENTER,
                    value,
                    FontId::proportional(
                        (style.size_cm * 10.0 / viewport_scale as f32 * sheet_scale)
                            .clamp(5.0, 22.0),
                    ),
                    plan_color(style.color),
                );
            }
        }
    }
}

fn plan_color(color: PlanColor) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ((color.0 >> 16) & 0xff) as u8,
        ((color.0 >> 8) & 0xff) as u8,
        (color.0 & 0xff) as u8,
        ((color.0 >> 24) & 0xff) as u8,
    )
}

fn default_new_view(home: &Home, kind: NewViewKind) -> Option<DrawingView> {
    let view = match kind {
        NewViewKind::SitePlan => DrawingView::new("Site plan", DrawingViewKind::SitePlan),
        NewViewKind::FloorPlan => {
            let level = home.levels.first()?;
            DrawingView::new(
                format!("{} floor plan", level.name),
                DrawingViewKind::FloorPlan {
                    level_id: Some(level.id.clone()),
                },
            )
        }
        NewViewKind::Elevation => DrawingView::new(
            "Elevation",
            DrawingViewKind::Elevation {
                facing: 0.0,
                ground: GroundSampling::default(),
                depth_cm: 3000.0,
            },
        ),
        NewViewKind::Section => DrawingView::new(
            "Section",
            DrawingViewKind::Section {
                identifier: "A".into(),
                start: PlanPoint::new(0.0, 0.0),
                end: PlanPoint::new(1000.0, 0.0),
                look: Side::Left,
                depth_cm: 3000.0,
            },
        ),
        NewViewKind::Profile => {
            let control = profile_controls(home).into_iter().next()?;
            DrawingView::new(
                format!("{} profile", control.1),
                DrawingViewKind::Profile {
                    control_id: control.0,
                },
            )
        }
        NewViewKind::FurnitureSchedule => {
            DrawingView::new("Furniture schedule", DrawingViewKind::FurnitureSchedule)
        }
        NewViewKind::View3d => DrawingView::new("3D presentation", DrawingViewKind::View3d),
    };
    Some(view)
}

fn default_sheet(sequence: usize) -> DrawingSheet {
    DrawingSheet {
        id: ObjectId::generated("sheet"),
        number: format!("A-{sequence:03}"),
        title: "Drawing sheet".into(),
        paper: PaperSize::A3,
        landscape: true,
        margin_mm: 10.0,
        revision: String::new(),
        date: chrono::Local::now().format("%Y-%m-%d").to_string(),
        viewports: Vec::new(),
        included: true,
    }
}

fn level_combo(ui: &mut egui::Ui, home: &Home, level_id: &mut Option<ObjectId>) {
    let selected = level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or("All / no level", |level| level.name.as_str());
    egui::ComboBox::from_id_salt("drawing_floor_level")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(level_id, None, "All / no level");
            for level in &home.levels {
                ui.selectable_value(level_id, Some(level.id.clone()), &level.name);
            }
        });
}

fn control_combo(ui: &mut egui::Ui, home: &Home, control_id: &mut ObjectId) {
    let controls = profile_controls(home);
    let selected = controls
        .iter()
        .find(|(id, _)| id == control_id)
        .map_or("Missing control", |(_, name)| name.as_str());
    egui::ComboBox::from_id_salt("drawing_profile_control")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (id, name) in controls {
                ui.selectable_value(control_id, id, name);
            }
        });
}

fn profile_controls(home: &Home) -> Vec<(ObjectId, String)> {
    home.terrain
        .as_ref()
        .into_iter()
        .flat_map(|terrain| &terrain.grading)
        .filter(|control| {
            matches!(
                control.kind,
                GradingKind::Path(_) | GradingKind::RetainingWall(_)
            )
        })
        .map(|control| (control.id.clone(), control.display_name()))
        .collect()
}

fn ground_sampling_editor(ui: &mut egui::Ui, home: &Home, ground: &mut GroundSampling) {
    let facade = matches!(ground, GroundSampling::FacadeOffset { .. });
    let mut use_facade = facade;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            if ui.radio(use_facade, "Facade offset").clicked() {
                use_facade = true;
                *ground = GroundSampling::FacadeOffset { offset_cm: 100.0 };
            }
            if ui.radio(!use_facade, "Trace").clicked() {
                use_facade = false;
                *ground = GroundSampling::Trace {
                    start: PlanPoint::new(0.0, 0.0),
                    end: PlanPoint::new(1000.0, 0.0),
                };
            }
        });
        match ground {
            GroundSampling::FacadeOffset { offset_cm } => {
                length_drag(ui, offset_cm, home, false);
            }
            GroundSampling::Trace { start, end } => {
                ui.label("Start");
                point_editor(ui, start, home);
                ui.label("End");
                point_editor(ui, end, home);
            }
        }
    });
}

fn point_editor(ui: &mut egui::Ui, point: &mut PlanPoint, home: &Home) {
    ui.horizontal(|ui| {
        length_drag(ui, &mut point.x, home, false);
        length_drag(ui, &mut point.y, home, false);
    });
}

fn length_drag(ui: &mut egui::Ui, value_cm: &mut f64, home: &Home, positive: bool) {
    let (factor, suffix) = length_unit(home, ui);
    let mut value = *value_cm / factor;
    let mut drag = egui::DragValue::new(&mut value)
        .speed(1.0 / factor)
        .suffix(format!(" {suffix}"));
    if positive {
        drag = drag.range(0.01..=1_000_000.0);
    }
    if ui.add(drag).changed() {
        *value_cm = value * factor;
    }
}

fn length_unit(_home: &Home, ui: &egui::Ui) -> (f64, &'static str) {
    let unit = ui
        .ctx()
        .data(|data| data.get_temp::<PreferenceLengthUnit>(egui::Id::new("drawing_length_unit")))
        .unwrap_or(PreferenceLengthUnit::Centimeter);
    match unit {
        PreferenceLengthUnit::Millimeter => (0.1, "mm"),
        PreferenceLengthUnit::Centimeter => (1.0, "cm"),
        PreferenceLengthUnit::Meter => (100.0, "m"),
        PreferenceLengthUnit::FootDecimals => (30.48, "ft"),
        _ => (2.54, "in"),
    }
}

fn paper_editor(ui: &mut egui::Ui, paper: &mut PaperSize) {
    let label = paper.label();
    egui::ComboBox::from_id_salt("drawing_sheet_paper")
        .selected_text(label)
        .show_ui(ui, |ui| {
            for candidate in PaperSize::STANDARD {
                ui.selectable_value(paper, candidate, candidate.label());
            }
            if ui
                .selectable_label(matches!(paper, PaperSize::Custom { .. }), "Custom")
                .clicked()
                && !matches!(paper, PaperSize::Custom { .. })
            {
                *paper = PaperSize::Custom {
                    width_mm: 297.0,
                    height_mm: 420.0,
                };
            }
        });
    if let PaperSize::Custom {
        width_mm,
        height_mm,
    } = paper
    {
        ui.add(egui::DragValue::new(width_mm).suffix(" mm"));
        ui.label("×");
        ui.add(egui::DragValue::new(height_mm).suffix(" mm"));
    }
}

fn scale_editor(ui: &mut egui::Ui, scale: &mut f64) {
    egui::ComboBox::from_id_salt("drawing_viewport_scale")
        .selected_text(scale_preset_label(*scale).unwrap_or("Custom"))
        .show_ui(ui, |ui| {
            for preset in [50.0, 100.0, 200.0, 500.0] {
                if ui
                    .selectable_label((*scale - preset).abs() < 1.0e-6, format!("1:{preset:.0}"))
                    .clicked()
                {
                    *scale = preset;
                }
            }
            let _ = ui.selectable_label(scale_preset_label(*scale).is_none(), "Custom");
        });
    ui.add(
        egui::DragValue::new(scale)
            .range(1.0..=100_000.0)
            .prefix("1:")
            .speed(10.0),
    );
}
