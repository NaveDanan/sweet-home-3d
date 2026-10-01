//! Shapes used by the native plan painter.
use eframe::egui::{self, Color32, Pos2, Stroke};

pub fn polygon_fill(points: &[Pos2], fill: Color32) -> egui::Shape {
    let coordinates: Vec<_> = points
        .iter()
        .flat_map(|p| [f64::from(p.x), f64::from(p.y)])
        .collect();
    let mut mesh = egui::Mesh::default();
    if let Ok(indices) = earcutr::earcut(&coordinates, &[], 2) {
        for &point in points {
            mesh.colored_vertex(point, fill);
        }
        mesh.indices.extend(indices.into_iter().map(|i| i as u32));
    }
    // Feathering each earcut triangle creates unbounded miters at thin ears.
    // The polygon already has its own outline; internal edges need no feather.
    egui::Shape::mesh(mesh)
}

pub fn outline(mut points: Vec<Pos2>, closed: bool, stroke: Stroke) -> egui::Shape {
    points.dedup();
    if closed && points.len() > 1 && points.first() != points.last() {
        points.push(points[0]);
    }
    // egui's open path tessellator bevels sharp joins; its closed path
    // tessellator uses unlimited miters, including at boolean-union slivers.
    egui::Shape::line(points, stroke)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stays_inside(points: Vec<Pos2>, shape: egui::Shape) {
        let ctx = egui::Context::default();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter().add(shape.clone());
        });
        let bounds = egui::Rect::from_points(&points).expand(3.0);
        let mut vertex_count = 0;
        for primitive in ctx.tessellate(output.shapes, 1.0) {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                for v in mesh.vertices {
                    vertex_count += 1;
                    assert!(
                        v.pos.is_finite() && bounds.contains(v.pos),
                        "phantom plan vertex {:?} beyond {:?}",
                        v.pos,
                        bounds
                    );
                }
            }
        }
        assert!(vertex_count > 0, "the shape must remain visible");
    }
    #[test]
    fn wall_union_with_nearly_reversing_edges_has_bounded_outline() {
        let points = vec![
            Pos2::new(101.77423, 941.5187),
            Pos2::new(149.7083, 1024.5428),
            Pos2::new(174.45883, 1047.1138),
            Pos2::new(136.84018, 1046.2545),
            Pos2::new(141.12955, 1039.0173),
            Pos2::new(136.84016, 1046.2545),
            Pos2::new(81.84946, 951.0079),
        ];
        stays_inside(
            points.clone(),
            outline(points, true, Stroke::new(1.0, Color32::BLACK)),
        );
    }
    #[test]
    fn thin_wall_fill_has_no_feather_spikes() {
        let points = vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(1000.0, 0.0),
            Pos2::new(1000.0, 0.01),
        ];
        stays_inside(points.clone(), polygon_fill(&points, Color32::GRAY));
    }
}
