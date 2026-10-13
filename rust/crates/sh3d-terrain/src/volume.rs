//! Cut and fill between two surfaces over a common analysis region.
//!
//! Both surfaces are piecewise linear, so their difference is linear on the
//! common subdivision of their triangles. Each common cell is split where
//! the difference changes sign and integrated exactly.
use geo::{BooleanOps, MultiPolygon};
use serde::{Deserialize, Serialize};
use sh3d_core::terrain::{ElevatedPoint, PlanPoint};

use crate::polygon;
use crate::surface::{Surface, plane};

/// Geometric estimate without soil expansion or compaction factors.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CutFill {
    /// Volume where Existing is above Proposed, cubic metres.
    pub cut_m3: f64,
    /// Volume where Proposed is above Existing, cubic metres.
    pub fill_m3: f64,
    /// Plan area where both surfaces have data, square metres.
    pub compared_area_m2: f64,
    /// Plan area of the region without data on either surface, square metres.
    pub excluded_area_m2: f64,
}

impl CutFill {
    /// Cut minus fill; positive is net excavation.
    pub fn net_m3(&self) -> f64 {
        self.cut_m3 - self.fill_m3
    }
    /// Cut plus fill.
    pub fn total_movement_m3(&self) -> f64 {
        self.cut_m3 + self.fill_m3
    }
}

/// Compares `existing` and `proposed` inside `region` (plan rings, union).
pub fn cut_fill(existing: &Surface, proposed: &Surface, region: &[Vec<PlanPoint>]) -> CutFill {
    let region = polygon::union_all(region);
    let region_area = polygon::multi_area(&region);
    let mut result = CutFill::default();
    let mut compared = 0.0;
    let Some((rlo, rhi)) = bounds(&region) else {
        return result;
    };
    for ia in existing.triangles_in(rlo, rhi) {
        let ta = existing.mesh().triangle(ia);
        let Some(pa) = plane(&ta) else { continue };
        let plan = ta.map(ElevatedPoint::plan);
        let clipped = MultiPolygon(vec![polygon::to_geo(&plan)]).intersection(&region);
        for piece in clipped.0.iter().flat_map(polygon::triangulate) {
            let lo = PlanPoint::new(
                piece.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
                piece.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
            );
            let hi = PlanPoint::new(
                piece.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
                piece.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
            );
            for ib in proposed.triangles_in(lo, hi) {
                let tb = proposed.mesh().triangle(ib);
                let Some(pb) = plane(&tb) else { continue };
                let cell = convex_clip(&piece, &tb.map(ElevatedPoint::plan));
                if cell.len() < 3 {
                    continue;
                }
                compared += polygon::signed_area(&cell).abs();
                let d: Vec<f64> = cell
                    .iter()
                    .map(|p| (pb[0] - pa[0]) * p.x + (pb[1] - pa[1]) * p.y + (pb[2] - pa[2]))
                    .collect();
                result.fill_m3 += integrate_positive(&cell, &d);
                let neg: Vec<f64> = d.iter().map(|v| -v).collect();
                result.cut_m3 += integrate_positive(&cell, &neg);
            }
        }
    }
    result.cut_m3 /= 1e6;
    result.fill_m3 /= 1e6;
    result.compared_area_m2 = compared / 1e4;
    result.excluded_area_m2 = ((region_area - compared) / 1e4).max(0.0);
    result
}

fn bounds(mp: &MultiPolygon<f64>) -> Option<(PlanPoint, PlanPoint)> {
    let pts: Vec<ElevatedPoint> = polygon::all_rings(mp)
        .into_iter()
        .flatten()
        .map(|p| ElevatedPoint::new(p.x, p.y, 0.0))
        .collect();
    crate::surface::bounds(&pts)
}

/// Sutherland-Hodgman clip of a convex polygon by a convex polygon.
fn convex_clip(subject: &[PlanPoint], clip: &[PlanPoint]) -> Vec<PlanPoint> {
    let orient = polygon::signed_area(clip).signum();
    let mut out = subject.to_vec();
    for k in 0..clip.len() {
        let (a, b) = (clip[k], clip[(k + 1) % clip.len()]);
        let side = |p: PlanPoint| orient * ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x));
        let input = std::mem::take(&mut out);
        for i in 0..input.len() {
            let (p, q) = (input[i], input[(i + 1) % input.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                out.push(polygon::lerp(p, q, sp / (sp - sq)));
            }
        }
        if out.len() < 3 {
            return Vec::new();
        }
    }
    out
}

/// Integral of `max(d, 0)` over a convex polygon where `d` is linear and
/// given at the vertices (plan cm, elevation cm -> cm^3).
fn integrate_positive(poly: &[PlanPoint], d: &[f64]) -> f64 {
    let mut pts = Vec::new();
    let mut vals = Vec::new();
    for i in 0..poly.len() {
        let j = (i + 1) % poly.len();
        if d[i] >= 0.0 {
            pts.push(poly[i]);
            vals.push(d[i]);
        }
        if (d[i] >= 0.0) != (d[j] >= 0.0) {
            let t = d[i] / (d[i] - d[j]);
            pts.push(polygon::lerp(poly[i], poly[j], t));
            vals.push(0.0);
        }
    }
    let mut v = 0.0;
    for i in 1..pts.len().saturating_sub(1) {
        let area = polygon::signed_area(&[pts[0], pts[i], pts[i + 1]]).abs();
        v += area * (vals[0] + vals[i] + vals[i + 1]) / 3.0;
    }
    v
}
