use super::*;
use sh3d_command::SiteController;
use sh3d_core::Site;

pub(super) struct SiteEditor {
    pub site: Site,
    pub origin: glam::Vec2,
    drag: Option<(usize, Site, glam::Vec2)>,
    warning: Vec<sh3d_core::ObjectId>,
    error: Option<String>,
}

impl SweetHome3dApp {
    pub(super) fn begin_site_editor(&mut self) {
        let fitted = Site::fitted(&self.home);
        self.site_editor = Some(SiteEditor {
            site: self.home.site.clone().unwrap_or_else(|| fitted.clone()),
            origin: glam::Vec2::new(fitted.x, fitted.y),
            drag: None,
            warning: Vec::new(),
            error: None,
        });
        self.frame_site_in_plan();
    }

    fn frame_site_in_plan(&mut self) {
        self.invalidate_plan_display_cache();
        if let Some((min, max)) = self.home_plan_bounds() {
            let span = max.max(glam::Vec2::splat(1000.0)) - min.min(glam::Vec2::ZERO)
                + glam::Vec2::splat(160.0);
            let scale = (self.last_plan_canvas_size.x / span.x)
                .min(self.last_plan_canvas_size.y / span.y)
                / JAVA_REFERENCE_RESOLUTION_SCALE;
            self.home.properties.insert(
                format!("{VISUAL_PROPERTY_PREFIX}PlanScale"),
                scale.clamp(0.01, 10.0).to_string(),
            );
            for axis in ["PlanViewportX", "PlanViewportY"] {
                self.home
                    .properties
                    .insert(format!("{VISUAL_PROPERTY_PREFIX}{axis}"), "0".into());
            }
        }
    }

    pub(super) fn show_site_editor(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.site_editor.take() else {
            return;
        };
        let (factor, unit) = match self.shell.state().unit {
            PreferenceLengthUnit::Millimeter => (0.1, "mm"),
            PreferenceLengthUnit::Centimeter => (1.0, "cm"),
            PreferenceLengthUnit::Meter => (100.0, "m"),
            PreferenceLengthUnit::FootDecimals => (30.48, "ft"),
            _ => (2.54, "in"),
        };
        let before = editor.site.clone();
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut delete = false;
        // Beside the plan rather than centered on it, so the boundary handles
        // stay reachable while the dialog is open.
        let position = ctx
            .input(|input| input.viewport().inner_rect)
            .map(|rect| rect.min + Vec2::new(30.0, 140.0));
        let mut window = dialog_theme::window("Define Site")
            .id(egui::Id::new("site_editor_dialog"))
            .open(&mut open)
            .resizable(false);
        if let Some(position) = position {
            window = window.current_pos(position);
        }
        window.show(ctx, |ui| {
            dialog_theme::apply(ui);
            ui.label("Set the real land dimensions. Drag the boundary handles in the plan.");
            ui.label("House geometry stays in place while you move the Site.");
            if self.home.environment.surroundings_preset() == "subron" {
                ui.label("The Road edge meets the subron sidewalk. Rotation changes the road-facing side.");
            }
            let mut width = editor.site.width / factor;
            let mut depth = editor.site.depth / factor;
            let mut x = (editor.site.x - editor.origin.x) / factor;
            let mut y = (editor.site.y - editor.origin.y) / factor;
            let mut angle = editor.site.angle.to_degrees();
            egui::Grid::new("site-dimensions")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    for (label, value) in [
                        ("Width", &mut width),
                        ("Depth", &mut depth),
                        ("Center offset X", &mut x),
                        ("Center offset Y", &mut y),
                    ] {
                        ui.label(label);
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(1.0 / factor)
                                .suffix(format!(" {unit}")),
                        );
                        ui.end_row();
                    }
                    ui.label("Rotation");
                    ui.add(egui::DragValue::new(&mut angle).speed(0.5).suffix("°"));
                    ui.end_row();
                });
            editor.site.width = width * factor;
            editor.site.depth = depth * factor;
            editor.site.x = editor.origin.x + x * factor;
            editor.site.y = editor.origin.y + y * factor;
            editor.site.angle = angle.to_radians();
            ui.label("Offsets are measured from the center of the house plan bounds.");
            let area = PlanMeasurementFormat::for_unit_system(self.plan_unit_system())
                .format_area_cm2(editor.site.area_cm2());
            ui.label(format!("Site area: {area}"));
            ui.checkbox(
                &mut editor.site.visible,
                "Show Site Boundary on plans and exports",
            );
            if ui.button("Fit around house").clicked() {
                let id = editor.site.id.clone();
                editor.site = Site::fitted(&self.home);
                editor.site.id = id;
                editor.warning.clear();
            }
            if let Some(error) = &editor.error {
                ui.colored_label(Color32::RED, error);
            }
            if editor.site != before {
                editor.warning.clear();
            }
            ui.separator();
            if !editor.warning.is_empty() {
                ui.label(
                    "These objects will remain editable in the plan and disappear from 3D:",
                );
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for id in &editor.warning {
                            let name = self
                                .home
                                .furniture
                                .iter()
                                .find(|p| &p.id == id)
                                .map(|p| p.name.as_str())
                                .or_else(|| {
                                    self.home
                                        .rooms
                                        .iter()
                                        .find(|r| &r.id == id)
                                        .and_then(|r| r.name.as_deref())
                                })
                                .unwrap_or(id.as_str());
                            ui.label(name);
                        }
                    });
                ui.horizontal(|ui| {
                    apply = ui.button("Accept boundary").clicked();
                    cancel = ui.button("Revert").clicked();
                });
            } else {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(editor.site.is_valid(), egui::Button::new("Apply"))
                        .clicked()
                    {
                        editor.warning =
                            SiteController::newly_off_site(&self.home, &editor.site);
                        apply = editor.warning.is_empty();
                    }
                    cancel = ui.button("Cancel").clicked();
                    if self.home.site.is_some() {
                        delete = ui.button("Delete Site").clicked();
                    }
                });
            }
        });
        if apply || delete {
            let site = if delete {
                None
            } else {
                Some(editor.site.clone())
            };
            match SiteController::apply(&mut self.home, &mut self.undo_history, site) {
                Ok(()) => {
                    self.finish_plan_property_edit(if delete {
                        "Site deleted"
                    } else {
                        "Site updated"
                    });
                    return;
                }
                Err(error) => editor.error = Some(error.into()),
            }
        }
        if open && !cancel {
            self.site_editor = Some(editor);
        } else {
            self.invalidate_plan_display_cache();
        }
    }

    pub(super) fn paint_site_handles(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        transform: PlanTransform,
    ) {
        let Some(editor) = &mut self.site_editor else {
            return;
        };
        if !editor.site.is_valid() {
            return;
        }
        let to_screen = |p: glam::Vec2| {
            let p = transform.model_to_screen(p);
            Pos2::new(p.x, p.y)
        };
        let corners = editor.site.corners();
        let screen = corners.map(to_screen);
        let color = Color32::from_rgb(54, 170, 145);
        painter.add(egui::Shape::closed_line(
            screen.to_vec(),
            Stroke::new(2.0, color),
        ));
        if self.home.environment.surroundings_preset() == "subron" {
            painter.line_segment([screen[0], screen[1]], Stroke::new(4.0, color));
            let road_label = to_screen(editor.site.world_point(glam::Vec2::new(
                0.0,
                -editor.site.depth * 0.5 - 14.0 / transform.pixels_per_centimeter,
            )));
            painter.text(
                road_label,
                egui::Align2::CENTER_CENTER,
                "Road",
                egui::FontId::proportional(14.0),
                color,
            );
        }
        let mut handles = corners.to_vec();
        for i in 0..4 {
            handles.push((corners[i] + corners[(i + 1) % 4]) * 0.5);
        }
        handles.push(glam::Vec2::new(editor.site.x, editor.site.y));
        handles.push(editor.site.world_point(glam::Vec2::new(
            0.0,
            -editor.site.depth * 0.5 + 25.0 / transform.pixels_per_centimeter,
        )));
        for (index, point) in handles.iter().enumerate() {
            let center = to_screen(*point);
            painter.circle_filled(center, 5.0, color);
            let response = ui.interact(
                egui::Rect::from_center_size(center, egui::vec2(18.0, 18.0)),
                ui.id().with(("site-handle", index)),
                egui::Sense::drag(),
            );
            if response.drag_started()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                editor.drag = Some((
                    index,
                    editor.site.clone(),
                    transform.screen_to_model(glam::Vec2::new(pointer.x, pointer.y)),
                ));
            }
        }
        if let Some((index, start, press)) = editor.drag.clone() {
            if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let current = transform.screen_to_model(glam::Vec2::new(pointer.x, pointer.y));
                if index == 8 {
                    let delta = current - press;
                    editor.site.x = start.x + delta.x;
                    editor.site.y = start.y + delta.y;
                } else if index == 9 {
                    let delta = current - glam::Vec2::new(start.x, start.y);
                    editor.site.angle = delta.y.atan2(delta.x) + std::f32::consts::FRAC_PI_2;
                } else {
                    let delta = glam::Vec2::from_angle(-start.angle).rotate(current - press);
                    let mut min = -glam::Vec2::new(start.width, start.depth) * 0.5;
                    let mut max = -min;
                    if matches!(index, 0 | 3 | 7) {
                        min.x = (min.x + delta.x).min(max.x - 1.0);
                    }
                    if matches!(index, 1 | 2 | 5) {
                        max.x = (max.x + delta.x).max(min.x + 1.0);
                    }
                    if matches!(index, 0 | 1 | 4) {
                        min.y = (min.y + delta.y).min(max.y - 1.0);
                    }
                    if matches!(index, 2 | 3 | 6) {
                        max.y = (max.y + delta.y).max(min.y + 1.0);
                    }
                    let center = start.world_point((min + max) * 0.5);
                    editor.site.x = center.x;
                    editor.site.y = center.y;
                    editor.site.width = max.x - min.x;
                    editor.site.depth = max.y - min.y;
                }
                editor.warning.clear();
            }
            if !ui.ctx().input(|i| i.pointer.primary_down()) {
                editor.drag = None;
            }
        }
    }
}
