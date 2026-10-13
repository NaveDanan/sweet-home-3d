//! Plan path approximation, stationing and offsets.
use sh3d_core::terrain::{PlanPath, PlanPoint};

const MAX_DEPTH: u32 = 12;

/// The polyline approximating a path within `tolerance_cm` chord deviation.
/// Closed paths do not repeat their first point.
pub fn approximate(path: &PlanPath, tolerance_cm: f64) -> Vec<PlanPoint> {
    let pts = dedup(&path.points);
    if !path.smooth || pts.len() < 3 {
        return pts;
    }
    let tolerance = tolerance_cm.max(0.01);
    let n = pts.len();
    let segments = if path.closed { n } else { n - 1 };
    let at = |i: isize| -> PlanPoint {
        if path.closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else if i < 0 {
            reflect(pts[0], pts[1])
        } else if i as usize >= n {
            reflect(pts[n - 1], pts[n - 2])
        } else {
            pts[i as usize]
        }
    };
    let mut out = vec![pts[0]];
    for i in 0..segments as isize {
        let ctrl = [at(i - 1), at(i), at(i + 1), at(i + 2)];
        subdivide(&ctrl, 0.0, 1.0, ctrl[1], ctrl[2], tolerance, 0, &mut out);
    }
    if path.closed {
        out.pop();
    }
    out
}

fn reflect(end: PlanPoint, neighbour: PlanPoint) -> PlanPoint {
    PlanPoint::new(2.0 * end.x - neighbour.x, 2.0 * end.y - neighbour.y)
}

#[allow(clippy::too_many_arguments)]
fn subdivide(
    ctrl: &[PlanPoint; 4],
    t0: f64,
    t1: f64,
    p0: PlanPoint,
    p1: PlanPoint,
    tolerance: f64,
    depth: u32,
    out: &mut Vec<PlanPoint>,
) {
    let tm = 0.5 * (t0 + t1);
    let pm = catmull_rom(ctrl, tm);
    let q1 = catmull_rom(ctrl, 0.5 * (t0 + tm));
    let q2 = catmull_rom(ctrl, 0.5 * (tm + t1));
    let deviation = segment_distance(pm, p0, p1)
        .max(segment_distance(q1, p0, p1))
        .max(segment_distance(q2, p0, p1));
    if depth < MAX_DEPTH && (deviation > tolerance || depth < 1) {
        subdivide(ctrl, t0, tm, p0, pm, tolerance, depth + 1, out);
        subdivide(ctrl, tm, t1, pm, p1, tolerance, depth + 1, out);
    } else {
        out.push(p1);
    }
}

/// Centripetal Catmull-Rom (alpha 0.5), which avoids cusps and overshoot loops.
fn catmull_rom(p: &[PlanPoint; 4], t: f64) -> PlanPoint {
    let knot = |a: PlanPoint, b: PlanPoint| a.distance(b).sqrt().max(1e-9);
    let t0 = 0.0;
    let t1 = t0 + knot(p[0], p[1]);
    let t2 = t1 + knot(p[1], p[2]);
    let t3 = t2 + knot(p[2], p[3]);
    let u = t1 + (t2 - t1) * t;
    let lerp = |a: PlanPoint, b: PlanPoint, ta: f64, tb: f64| {
        let w = (u - ta) / (tb - ta);
        PlanPoint::new(a.x + (b.x - a.x) * w, a.y + (b.y - a.y) * w)
    };
    let a1 = lerp(p[0], p[1], t0, t1);
    let a2 = lerp(p[1], p[2], t1, t2);
    let a3 = lerp(p[2], p[3], t2, t3);
    let b1 = lerp(a1, a2, t0, t2);
    let b2 = lerp(a2, a3, t1, t3);
    lerp(b1, b2, t1, t2)
}

pub fn dedup(points: &[PlanPoint]) -> Vec<PlanPoint> {
    let mut out: Vec<PlanPoint> = Vec::with_capacity(points.len());
    for p in points {
        if out.last().is_none_or(|q| q.distance(*p) > 1e-6) {
            out.push(*p);
        }
    }
    out
}

pub fn segment_distance(p: PlanPoint, a: PlanPoint, b: PlanPoint) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.distance(PlanPoint::new(a.x + dx * t, a.y + dy * t))
}

/// Cumulative horizontal distance at each vertex.
pub fn stations(points: &[PlanPoint]) -> Vec<f64> {
    let mut s = 0.0;
    let mut out = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            s += points[i - 1].distance(*p);
        }
        out.push(s);
    }
    out
}

pub fn length(points: &[PlanPoint]) -> f64 {
    stations(points).last().copied().unwrap_or(0.0)
}

/// Unit normal to the left of travel direction `(dx, dy)`; plan Y points down
/// on screen, so travelling toward +X the left side is toward -Y.
pub fn left_normal(dx: f64, dy: f64) -> (f64, f64) {
    let len = dx.hypot(dy);
    if len <= 0.0 {
        (0.0, 0.0)
    } else {
        (dy / len, -dx / len)
    }
}

/// Offsets an open polyline by `distance` to its left (negative: right) with
/// mitred joins limited to four times the distance.
pub fn offset(points: &[PlanPoint], distance: f64) -> Vec<PlanPoint> {
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let normal =
        |i: usize| left_normal(points[i + 1].x - points[i].x, points[i + 1].y - points[i].y);
    (0..n)
        .map(|i| {
            let (nx, ny) = if i == 0 {
                normal(0)
            } else if i == n - 1 {
                normal(n - 2)
            } else {
                let (a, b) = (normal(i - 1), normal(i));
                let (sx, sy) = (a.0 + b.0, a.1 + b.1);
                let len = sx.hypot(sy);
                if len < 1e-9 {
                    b
                } else {
                    let (mx, my) = (sx / len, sy / len);
                    let cos = (mx * b.0 + my * b.1).max(0.25);
                    (mx / cos, my / cos)
                }
            };
            PlanPoint::new(points[i].x + nx * distance, points[i].y + ny * distance)
        })
        .collect()
}

/// Inserts vertices so that no segment is longer than `max_step`, keeping the
/// original vertices.
pub fn densify(points: &[PlanPoint], max_step: f64) -> Vec<PlanPoint> {
    let mut out = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            let a = points[i - 1];
            let n = (a.distance(*p) / max_step).ceil().max(1.0) as usize;
            for k in 1..n {
                let t = k as f64 / n as f64;
                out.push(PlanPoint::new(a.x + (p.x - a.x) * t, a.y + (p.y - a.y) * t));
            }
        }
        out.push(*p);
    }
    out
}

/// Inserts a vertex at each requested station (profile stations), keeping
/// the original vertices.
pub fn insert_stations(points: &[PlanPoint], wanted: &[f64]) -> Vec<PlanPoint> {
    let st = stations(points);
    let mut out = Vec::with_capacity(points.len() + wanted.len());
    for i in 0..points.len() {
        out.push(points[i]);
        if i + 1 < points.len() {
            let (s0, s1) = (st[i], st[i + 1]);
            let mut inner: Vec<f64> = wanted
                .iter()
                .copied()
                .filter(|s| *s > s0 + 1e-6 && *s < s1 - 1e-6)
                .collect();
            inner.sort_by(f64::total_cmp);
            for s in inner {
                let t = (s - s0) / (s1 - s0);
                let (a, b) = (points[i], points[i + 1]);
                out.push(PlanPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        }
    }
    out
}

/// Nearest station along the polyline and the plan distance to it.
pub fn project(points: &[PlanPoint], p: PlanPoint) -> Option<(f64, f64)> {
    let st = stations(points);
    let mut best: Option<(f64, f64)> = None;
    for i in 0..points.len().saturating_sub(1) {
        let (a, b) = (points[i], points[i + 1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = PlanPoint::new(a.x + dx * t, a.y + dy * t);
        let d = q.distance(p);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((st[i] + (st[i + 1] - st[i]) * t, d));
        }
    }
    best
}

/// Point and unit direction at a station, clamped to the path ends.
pub fn point_at_station(points: &[PlanPoint], station: f64) -> Option<(PlanPoint, (f64, f64))> {
    if points.len() < 2 {
        return None;
    }
    let st = stations(points);
    let i = st
        .partition_point(|s| *s <= station)
        .clamp(1, points.len() - 1)
        - 1;
    let (a, b) = (points[i], points[i + 1]);
    let len = st[i + 1] - st[i];
    let t = if len > 0.0 {
        ((station - st[i]) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let dl = dx.hypot(dy).max(1e-12);
    Some((
        PlanPoint::new(a.x + dx * t, a.y + dy * t),
        (dx / dl, dy / dl),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_path_passes_through_controls_within_tolerance() {
        let path = PlanPath {
            points: vec![
                PlanPoint::new(0.0, 0.0),
                PlanPoint::new(1000.0, 500.0),
                PlanPoint::new(2000.0, 0.0),
                PlanPoint::new(3000.0, 600.0),
            ],
            closed: false,
            smooth: true,
        };
        let fine = approximate(&path, 0.05);
        let coarse = approximate(&path, 5.0);
        for control in &path.points {
            assert!(fine.iter().any(|p| p.distance(*control) < 1e-9));
            assert!(coarse.iter().any(|p| p.distance(*control) < 1e-9));
        }
        assert!(coarse.len() < fine.len());
        // Every fine vertex lies within the coarse tolerance of the coarse polyline.
        for p in &fine {
            let d = coarse
                .windows(2)
                .map(|w| segment_distance(*p, w[0], w[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(d <= 5.0 + 1e-6, "{d}");
        }
    }

    #[test]
    fn offsets_follow_left_side_convention() {
        let line = [PlanPoint::new(0.0, 0.0), PlanPoint::new(100.0, 0.0)];
        let left = offset(&line, 10.0);
        assert!((left[0].y - -10.0).abs() < 1e-12 && (left[1].y - -10.0).abs() < 1e-12);
        let (s, d) = project(&line, PlanPoint::new(40.0, 7.0)).unwrap();
        assert!((s - 40.0).abs() < 1e-12 && (d - 7.0).abs() < 1e-12);
    }
}
