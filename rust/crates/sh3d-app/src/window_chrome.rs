//! Main-window controls drawn in the application's theme.
use crate::theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, Vec2, ViewportCommand};

/// Returns true when Close is clicked so the app can run its save prompt.
pub fn controls(ui: &mut egui::Ui) -> bool {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let mut close = false;
    for (index, label) in [
        (0, "Close"),
        (
            1,
            if maximized {
                "Restore window"
            } else {
                "Maximize"
            },
        ),
        (2, "Minimize"),
    ] {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(38.0, 28.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let palette = theme::palette();
        let hover = ui
            .ctx()
            .animate_bool_with_time(response.id, response.hovered(), 0.12);
        let pressed = ui.ctx().animate_bool_with_time(
            response.id.with("press"),
            response.is_pointer_button_down_on(),
            0.08,
        );
        let target = if index == 0 {
            Color32::from_rgb(210, 53, 64)
        } else {
            palette.button_hovered
        };
        ui.painter().rect_filled(
            rect.shrink(1.0),
            5,
            theme::mix(palette.window, target, hover),
        );
        let ink = if index == 0 {
            theme::mix(palette.icon, Color32::WHITE, hover)
        } else {
            palette.icon
        };
        let icon = Rect::from_center_size(
            rect.center() + Vec2::new(0.0, pressed),
            Vec2::splat(10.0 - pressed),
        );
        let stroke = Stroke::new(1.3, ink);
        match index {
            0 => {
                ui.painter()
                    .line_segment([icon.left_top(), icon.right_bottom()], stroke);
                ui.painter()
                    .line_segment([icon.right_top(), icon.left_bottom()], stroke);
            }
            1 => {
                if maximized {
                    // Restore: two overlapping windows, the back one peeking
                    // out above and to the right of the front one.
                    let side = icon.width() * 0.75;
                    let offset = icon.width() - side;
                    let back =
                        Rect::from_min_size(icon.min + Vec2::new(offset, 0.0), Vec2::splat(side));
                    let front =
                        Rect::from_min_size(icon.min + Vec2::new(0.0, offset), Vec2::splat(side));
                    ui.painter()
                        .rect_stroke(back, 0, stroke, egui::StrokeKind::Inside);
                    ui.painter()
                        .rect_filled(front, 0, theme::mix(palette.window, target, hover));
                    ui.painter()
                        .rect_stroke(front, 0, stroke, egui::StrokeKind::Inside);
                } else {
                    ui.painter()
                        .rect_stroke(icon, 0, stroke, egui::StrokeKind::Inside);
                }
            }
            _ => {
                ui.painter()
                    .line_segment([icon.left_center(), icon.right_center()], stroke);
            }
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(2.0),
                4,
                Stroke::new(1.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            match index {
                0 => close = true,
                1 => ui
                    .ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
        response.on_hover_text(label);
    }
    close
}

pub fn drag_region(ui: &egui::Ui, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let response = ui.interact(rect, ui.id().with("window_drag"), Sense::click_and_drag());
    if response.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if response.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub fn resize_edges(ctx: &egui::Context) {
    if ctx.input(|i| {
        i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
    }) {
        return;
    }
    let bounds = ctx.input(|i| i.content_rect());
    use egui::{CursorIcon as C, ResizeDirection as D};
    let edges = [
        (
            D::NorthWest,
            C::ResizeNwSe,
            Rect::from_min_size(bounds.min, Vec2::splat(7.0)),
        ),
        (
            D::NorthEast,
            C::ResizeNeSw,
            Rect::from_min_size(bounds.right_top() - Vec2::new(7.0, 0.0), Vec2::splat(7.0)),
        ),
        (
            D::SouthWest,
            C::ResizeNeSw,
            Rect::from_min_size(bounds.left_bottom() - Vec2::new(0.0, 7.0), Vec2::splat(7.0)),
        ),
        (
            D::SouthEast,
            C::ResizeNwSe,
            Rect::from_min_size(bounds.max - Vec2::splat(7.0), Vec2::splat(7.0)),
        ),
        (
            D::North,
            C::ResizeVertical,
            Rect::from_min_max(bounds.min, bounds.right_top() + Vec2::new(0.0, 4.0)),
        ),
        (
            D::South,
            C::ResizeVertical,
            Rect::from_min_max(bounds.left_bottom() - Vec2::new(0.0, 4.0), bounds.max),
        ),
        (
            D::West,
            C::ResizeHorizontal,
            Rect::from_min_max(bounds.min, bounds.left_bottom() + Vec2::new(4.0, 0.0)),
        ),
        (
            D::East,
            C::ResizeHorizontal,
            Rect::from_min_max(bounds.right_top() - Vec2::new(4.0, 0.0), bounds.max),
        ),
    ];
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    for (direction, cursor, rect) in edges {
        if pointer.is_some_and(|p| rect.contains(p)) {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
            }
            break;
        }
    }
}
