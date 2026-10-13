//! Small exact-ish polygon helpers on `f64` plan coordinates.
use geo::{BooleanOps, Coord, LineString, MultiPolygon, Polygon};
use sh3d_core::terrain::PlanPoint;

pub const EPS: f64 = 1e-7;

pub fn signed_area(ring: &[PlanPoint]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        * 0.5
}

/// Even-odd containment; points on the boundary count as inside.
pub fn contains(ring: &[PlanPoint], p: PlanPoint) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if crate::path::segment_distance(p, a, b) <= 1e-6 {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Parameters `(t, u)` of a proper or touching intersection of `ab` and `cd`.
pub fn segment_intersection(
    a: PlanPoint,
    b: PlanPoint,
    c: PlanPoint,
    d: PlanPoint,
) -> Option<(f64, f64)> {
    let r = (b.x - a.x, b.y - a.y);
    let s = (d.x - c.x, d.y - c.y);
    let denom = r.0 * s.1 - r.1 * s.0;
    let scale = (r.0.hypot(r.1) * s.0.hypot(s.1)).max(1e-30);
    if denom.abs() <= 1e-12 * scale {
        return None;
    }
    let q = (c.x - a.x, c.y - a.y);
    let t = (q.0 * s.1 - q.1 * s.0) / denom;
    let u = (q.0 * r.1 - q.1 * r.0) / denom;
    ((-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&u)).then_some((t, u))
}

pub fn lerp(a: PlanPoint, b: PlanPoint, t: f64) -> PlanPoint {
    PlanPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// The first location where a closed ring crosses itself, if any.
pub fn self_intersection(ring: &[PlanPoint]) -> Option<PlanPoint> {
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let (c, d) = (ring[j], ring[(j + 1) % n]);
            if let Some((t, _)) = segment_intersection(a, b, c, d) {
                return Some(lerp(a, b, t));
            }
        }
    }
    None
}

/// A ring problem description, or `None` for a usable simple polygon.
pub fn ring_problem(ring: &[PlanPoint]) -> Option<(String, Option<PlanPoint>)> {
    if ring.len() < 3 {
        return Some(("needs at least three points".into(), ring.first().copied()));
    }
    if ring.iter().any(|p| !p.is_finite()) {
        return Some(("has non-finite coordinates".into(), None));
    }
    if let Some(p) = self_intersection(ring) {
        return Some(("crosses itself".into(), Some(p)));
    }
    (signed_area(ring).abs() < 1.0).then(|| ("has no area".into(), Some(ring[0])))
}

pub fn to_geo(ring: &[PlanPoint]) -> Polygon<f64> {
    Polygon::new(
        LineString::from(
            ring.iter()
                .map(|p| Coord { x: p.x, y: p.y })
                .collect::<Vec<_>>(),
        ),
        Vec::new(),
    )
}

pub fn union_all(rings: &[Vec<PlanPoint>]) -> MultiPolygon<f64> {
    let mut out = MultiPolygon::<f64>(Vec::new());
    for ring in rings {
        out = out.union(&MultiPolygon(vec![to_geo(ring)]));
    }
    out
}

pub fn ring_points(ls: &LineString<f64>) -> Vec<PlanPoint> {
    let mut pts: Vec<PlanPoint> = ls.0.iter().map(|c| PlanPoint::new(c.x, c.y)).collect();
    if pts.len() > 1 && pts.first().map(|p| (p.x, p.y)) == pts.last().map(|p| (p.x, p.y)) {
        pts.pop();
    }
    pts
}

/// All exterior and interior rings of a multipolygon.
pub fn all_rings(mp: &MultiPolygon<f64>) -> Vec<Vec<PlanPoint>> {
    mp.0.iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors().iter()))
        .map(ring_points)
        .collect()
}

pub fn multi_contains(mp: &MultiPolygon<f64>, p: PlanPoint) -> bool {
    mp.0.iter().any(|poly| {
        contains(&ring_points(poly.exterior()), p)
            && !poly.interiors().iter().any(|hole| {
                let ring = ring_points(hole);
                contains(&ring, p) && !on_ring(&ring, p)
            })
    })
}

pub fn on_ring(ring: &[PlanPoint], p: PlanPoint) -> bool {
    let n = ring.len();
    (0..n).any(|i| crate::path::segment_distance(p, ring[i], ring[(i + 1) % n]) <= 1e-6)
}

pub fn multi_area(mp: &MultiPolygon<f64>) -> f64 {
    mp.0.iter()
        .map(|p| {
            signed_area(&ring_points(p.exterior())).abs()
                - p.interiors()
                    .iter()
                    .map(|h| signed_area(&ring_points(h)).abs())
                    .sum::<f64>()
        })
        .sum()
}

/// Triangulates a polygon with holes (earcut), returning plan triangles.
pub fn triangulate(poly: &Polygon<f64>) -> Vec<[PlanPoint; 3]> {
    let mut flat = Vec::new();
    let mut hole_starts = Vec::new();
    let mut points = Vec::new();
    for (k, ring) in std::iter::once(poly.exterior())
        .chain(poly.interiors().iter())
        .enumerate()
    {
        let pts = ring_points(ring);
        if pts.len() < 3 {
            if k == 0 {
                return Vec::new();
            }
            continue;
        }
        if k > 0 {
            hole_starts.push(points.len());
        }
        for p in pts {
            flat.push(p.x);
            flat.push(p.y);
            points.push(p);
        }
    }
    let Ok(indices) = earcutr::earcut(&flat, &hole_starts, 2) else {
        return Vec::new();
    };
    indices
        .chunks_exact(3)
        .map(|t| [points[t[0]], points[t[1]], points[t[2]]])
        .filter(|t| signed_area(t).abs() > 1e-9)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_validation_finds_bow_ties() {
        let bow = [
            PlanPoint::new(0.0, 0.0),
            PlanPoint::new(100.0, 100.0),
            PlanPoint::new(100.0, 0.0),
            PlanPoint::new(0.0, 100.0),
        ];
        let (msg, at) = ring_problem(&bow).unwrap();
        assert!(msg.contains("crosses"));
        let at = at.unwrap();
        assert!((at.x - 50.0).abs() < 1e-9 && (at.y - 50.0).abs() < 1e-9);
        let square = [
            PlanPoint::new(0.0, 0.0),
            PlanPoint::new(100.0, 0.0),
            PlanPoint::new(100.0, 100.0),
            PlanPoint::new(0.0, 100.0),
        ];
        assert!(ring_problem(&square).is_none());
        assert!(contains(&square, PlanPoint::new(100.0, 50.0)));
    }
}
