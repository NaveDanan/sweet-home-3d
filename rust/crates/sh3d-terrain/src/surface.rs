//! An evaluated terrain surface: an indexed triangle mesh with spatial
//! lookup and the shared queries every presentation uses.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sh3d_core::terrain::{ElevatedPoint, PlanPoint, SlopeUnit};

use crate::polygon;

/// Plan triangles with model elevations. Vertices are shared between
/// adjacent triangles except across no-ground strips and holes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TerrainMesh {
    pub vertices: Vec<ElevatedPoint>,
    pub triangles: Vec<[u32; 3]>,
}

impl TerrainMesh {
    pub fn triangle(&self, i: usize) -> [ElevatedPoint; 3] {
        self.triangles[i].map(|v| self.vertices[v as usize])
    }
    /// Merges coincident vertices (within 1e-4 cm) and drops degenerate triangles.
    pub fn welded(triangles: impl IntoIterator<Item = [ElevatedPoint; 3]>) -> Self {
        let mut mesh = Self::default();
        let mut index = HashMap::<(i64, i64, i64), u32>::new();
        for tri in triangles {
            let ids = tri.map(|p| {
                let key = (quant(p.x), quant(p.y), quant(p.z));
                *index.entry(key).or_insert_with(|| {
                    mesh.vertices.push(p);
                    (mesh.vertices.len() - 1) as u32
                })
            });
            if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
                let area = polygon::signed_area(&tri.map(ElevatedPoint::plan));
                if area.abs() > 1e-9 {
                    // Counter-clockwise in plan coordinates.
                    mesh.triangles.push(if area > 0.0 {
                        ids
                    } else {
                        [ids[0], ids[2], ids[1]]
                    });
                }
            }
        }
        mesh
    }
    pub fn plan_area(&self) -> f64 {
        (0..self.triangles.len())
            .map(|i| polygon::signed_area(&self.triangle(i).map(ElevatedPoint::plan)).abs())
            .sum()
    }
    /// Edges used by exactly one triangle: the coverage and hole outlines.
    pub fn boundary_edges(&self) -> Vec<[u32; 2]> {
        let mut count = HashMap::<(u32, u32), (u32, [u32; 2])>::new();
        for t in &self.triangles {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let e = count.entry((a.min(b), a.max(b))).or_insert((0, [a, b]));
                e.0 += 1;
            }
        }
        let mut edges: Vec<[u32; 2]> = count
            .into_values()
            .filter(|(n, _)| *n == 1)
            .map(|(_, e)| e)
            .collect();
        edges.sort();
        edges
    }
}

pub(crate) fn quant(v: f64) -> i64 {
    (v * 1e4).round() as i64
}

/// Plane coefficients `z = a x + b y + c` of a non-vertical triangle.
pub fn plane(t: &[ElevatedPoint; 3]) -> Option<[f64; 3]> {
    let (ux, uy, uz) = (t[1].x - t[0].x, t[1].y - t[0].y, t[1].z - t[0].z);
    let (vx, vy, vz) = (t[2].x - t[0].x, t[2].y - t[0].y, t[2].z - t[0].z);
    let det = ux * vy - uy * vx;
    if det.abs() < 1e-12 {
        return None;
    }
    let a = (uz * vy - uy * vz) / det;
    let b = (ux * vz - uz * vx) / det;
    Some([a, b, t[0].z - a * t[0].x - b * t[0].y])
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Slope {
    /// Rise over horizontal run.
    pub grade: f64,
    /// Plan direction of steepest descent, radians; meaningless when `flat`.
    pub downhill: f64,
    pub flat: bool,
}

/// Grades below this rise/run are reported as flat (no downhill direction).
pub const FLAT_GRADE: f64 = 0.005;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourLine {
    pub elevation: f64,
    pub points: Vec<PlanPoint>,
    pub closed: bool,
}

/// One continuous piece of a ground profile: `(station_cm, elevation_cm)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileRun {
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlowArrow {
    pub position: PlanPoint,
    pub slope: Slope,
}

#[derive(Debug, Clone)]
struct Grid {
    origin: PlanPoint,
    cell: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(mesh: &TerrainMesh) -> Option<Self> {
        let (min, max) = bounds(&mesh.vertices)?;
        let n = mesh.triangles.len().max(1) as f64;
        let area = ((max.x - min.x) * (max.y - min.y)).max(1.0);
        let cell = (area / n).sqrt().max(1.0) * 1.5;
        let cols = (((max.x - min.x) / cell).floor() as usize + 1).min(4096);
        let rows = (((max.y - min.y) / cell).floor() as usize + 1).min(4096);
        let cell = cell
            .max((max.x - min.x) / cols as f64)
            .max((max.y - min.y) / rows as f64);
        let mut grid = Self {
            origin: min,
            cell,
            cols,
            rows,
            cells: vec![Vec::new(); cols * rows],
        };
        for (i, t) in mesh.triangles.iter().enumerate() {
            let pts = t.map(|v| mesh.vertices[v as usize].plan());
            let (lo, hi) = bounds_plan(&pts);
            let (c0, r0) = grid.cell_of(lo);
            let (c1, r1) = grid.cell_of(hi);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    grid.cells[r * cols + c].push(i as u32);
                }
            }
        }
        Some(grid)
    }
    fn cell_of(&self, p: PlanPoint) -> (usize, usize) {
        let c = ((p.x - self.origin.x) / self.cell)
            .floor()
            .clamp(0.0, (self.cols - 1) as f64) as usize;
        let r = ((p.y - self.origin.y) / self.cell)
            .floor()
            .clamp(0.0, (self.rows - 1) as f64) as usize;
        (c, r)
    }
    fn candidates(&self, lo: PlanPoint, hi: PlanPoint) -> Vec<u32> {
        let (c0, r0) = self.cell_of(lo);
        let (c1, r1) = self.cell_of(hi);
        let mut out = Vec::new();
        for r in r0..=r1 {
            for c in c0..=c1 {
                out.extend_from_slice(&self.cells[r * self.cols + c]);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

pub fn bounds(points: &[ElevatedPoint]) -> Option<(PlanPoint, PlanPoint)> {
    let first = points.first()?;
    let mut lo = first.plan();
    let mut hi = lo;
    for p in points {
        lo = PlanPoint::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = PlanPoint::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    Some((lo, hi))
}

fn bounds_plan(points: &[PlanPoint]) -> (PlanPoint, PlanPoint) {
    let mut lo = points[0];
    let mut hi = lo;
    for p in points {
        lo = PlanPoint::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = PlanPoint::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    (lo, hi)
}

/// Barycentric coordinates of `p` in a plan triangle.
fn barycentric(t: &[ElevatedPoint; 3], p: PlanPoint) -> Option<[f64; 3]> {
    let det = (t[1].y - t[2].y) * (t[0].x - t[2].x) + (t[2].x - t[1].x) * (t[0].y - t[2].y);
    if det.abs() < 1e-14 {
        return None;
    }
    let l0 = ((t[1].y - t[2].y) * (p.x - t[2].x) + (t[2].x - t[1].x) * (p.y - t[2].y)) / det;
    let l1 = ((t[2].y - t[0].y) * (p.x - t[2].x) + (t[0].x - t[2].x) * (p.y - t[2].y)) / det;
    Some([l0, l1, 1.0 - l0 - l1])
}

/// An evaluated terrain surface. Elevations outside its triangles are
/// unknown: queries return `None` rather than zero.
#[derive(Debug, Clone)]
pub struct Surface {
    mesh: TerrainMesh,
    grid: Option<Grid>,
}

impl PartialEq for Surface {
    fn eq(&self, other: &Self) -> bool {
        self.mesh == other.mesh
    }
}

impl Surface {
    pub fn from_mesh(mesh: TerrainMesh) -> Self {
        let grid = Grid::new(&mesh);
        Self { mesh, grid }
    }
    pub fn mesh(&self) -> &TerrainMesh {
        &self.mesh
    }
    pub fn triangle_count(&self) -> usize {
        self.mesh.triangles.len()
    }
    pub fn bounds(&self) -> Option<(PlanPoint, PlanPoint)> {
        bounds(&self.mesh.vertices)
    }
    pub fn elevation_range(&self) -> Option<(f64, f64)> {
        let mut it = self.mesh.vertices.iter().map(|v| v.z);
        let first = it.next()?;
        Some(it.fold((first, first), |(a, b), z| (a.min(z), b.max(z))))
    }
    pub fn area(&self) -> f64 {
        self.mesh.plan_area()
    }

    /// Triangles whose plan bounds overlap the box.
    pub fn triangles_in(&self, lo: PlanPoint, hi: PlanPoint) -> Vec<usize> {
        let Some(grid) = &self.grid else {
            return Vec::new();
        };
        grid.candidates(lo, hi)
            .into_iter()
            .map(|i| i as usize)
            .filter(|&i| {
                let (a, b) = bounds_plan(&self.mesh.triangle(i).map(ElevatedPoint::plan));
                a.x <= hi.x && b.x >= lo.x && a.y <= hi.y && b.y >= lo.y
            })
            .collect()
    }

    pub fn locate(&self, p: PlanPoint) -> Option<usize> {
        let grid = self.grid.as_ref()?;
        let mut best: Option<(usize, f64)> = None;
        for i in grid.candidates(p, p) {
            let t = self.mesh.triangle(i as usize);
            if let Some(l) = barycentric(&t, p) {
                let worst = l.iter().copied().fold(f64::INFINITY, f64::min);
                if worst >= -1e-9 {
                    return Some(i as usize);
                }
                if worst >= -1e-6 && best.is_none_or(|(_, w)| worst > w) {
                    best = Some((i as usize, worst));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    /// Ground elevation, or `None` with no data (outside coverage, inside a
    /// retaining wall or step strip, or in an excluded hole).
    pub fn sample(&self, p: PlanPoint) -> Option<f64> {
        let i = self.locate(p)?;
        let t = self.mesh.triangle(i);
        let l = barycentric(&t, p)?;
        Some(l[0] * t[0].z + l[1] * t[1].z + l[2] * t[2].z)
    }

    /// Samples just to one side of a boundary, nudging toward `toward`.
    pub fn sample_toward(&self, p: PlanPoint, toward: PlanPoint) -> Option<f64> {
        let d = p.distance(toward);
        if d <= 0.0 {
            return self.sample(p);
        }
        let k = 1e-3 / d;
        self.sample(PlanPoint::new(
            p.x + (toward.x - p.x) * k,
            p.y + (toward.y - p.y) * k,
        ))
    }

    /// Upward unit normal in plan/elevation axes `(x, y, z=elevation)`.
    pub fn normal(&self, p: PlanPoint) -> Option<[f64; 3]> {
        let [a, b, _] = plane(&self.mesh.triangle(self.locate(p)?))?;
        let len = (a * a + b * b + 1.0).sqrt();
        Some([-a / len, -b / len, 1.0 / len])
    }

    pub fn slope(&self, p: PlanPoint) -> Option<Slope> {
        Some(slope_of_plane(plane(&self.mesh.triangle(self.locate(p)?))?))
    }

    /// Constant-elevation contour polylines at multiples of `interval_cm`.
    pub fn contours(&self, interval_cm: f64) -> Vec<ContourLine> {
        let Some((lo, hi)) = self.elevation_range() else {
            return Vec::new();
        };
        if !(interval_cm > 0.0) || (hi - lo) / interval_cm > 10_000.0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut k = (lo / interval_cm).ceil() as i64;
        while (k as f64) * interval_cm <= hi {
            out.extend(self.contour_at((k as f64) * interval_cm));
            k += 1;
        }
        out
    }

    pub fn contour_at(&self, level: f64) -> Vec<ContourLine> {
        let mesh = &self.mesh;
        // Vertices exactly on the level count as above, so every crossing is
        // attributed to exactly one edge.
        let above = |v: u32| mesh.vertices[v as usize].z >= level;
        let edge_point = |a: u32, b: u32| {
            let (pa, pb) = (mesh.vertices[a as usize], mesh.vertices[b as usize]);
            let t = (level - pa.z) / (pb.z - pa.z);
            PlanPoint::new(pa.x + (pb.x - pa.x) * t, pa.y + (pb.y - pa.y) * t)
        };
        let key = |a: u32, b: u32| (a.min(b), a.max(b));
        let mut segments: Vec<[(u32, u32); 2]> = Vec::new();
        for t in &mesh.triangles {
            let mut crossing = Vec::with_capacity(2);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if above(a) != above(b) {
                    crossing.push(key(a, b));
                }
            }
            if crossing.len() == 2 {
                segments.push([crossing[0], crossing[1]]);
            }
        }
        let mut by_edge = HashMap::<(u32, u32), Vec<usize>>::new();
        for (i, s) in segments.iter().enumerate() {
            by_edge.entry(s[0]).or_default().push(i);
            by_edge.entry(s[1]).or_default().push(i);
        }
        let mut used = vec![false; segments.len()];
        let mut lines = Vec::new();
        let mut order: Vec<usize> = (0..segments.len()).collect();
        // Start open chains at their ends so they are not split.
        order.sort_by_key(|&i| {
            let ends = segments[i].iter().filter(|e| by_edge[e].len() == 1).count();
            std::cmp::Reverse(ends)
        });
        for start in order {
            if used[start] {
                continue;
            }
            used[start] = true;
            let [e0, e1] = segments[start];
            let (first, mut current) = if by_edge[&e1].len() == 1 && by_edge[&e0].len() > 1 {
                (e1, e0)
            } else {
                (e0, e1)
            };
            let mut edges = vec![first, current];
            loop {
                let next = by_edge[&current].iter().copied().find(|&i| !used[i]);
                let Some(i) = next else { break };
                used[i] = true;
                current = if segments[i][0] == current {
                    segments[i][1]
                } else {
                    segments[i][0]
                };
                edges.push(current);
            }
            let closed = edges.len() > 2 && edges.first() == edges.last();
            if closed {
                edges.pop();
            }
            lines.push(ContourLine {
                elevation: level,
                points: edges.iter().map(|&(a, b)| edge_point(a, b)).collect(),
                closed,
            });
        }
        lines.sort_by(|a, b| {
            let (pa, pb) = (a.points[0], b.points[0]);
            pa.x.total_cmp(&pb.x).then(pa.y.total_cmp(&pb.y))
        });
        lines
    }

    /// Ground profile along the straight plan line `a -> b`, in continuous
    /// runs; gaps mark no data (holes, walls, outside coverage).
    pub fn section(&self, a: PlanPoint, b: PlanPoint) -> Vec<ProfileRun> {
        let len = a.distance(b);
        if len <= 0.0 {
            return Vec::new();
        }
        let lo = PlanPoint::new(a.x.min(b.x), a.y.min(b.y));
        let hi = PlanPoint::new(a.x.max(b.x), a.y.max(b.y));
        let mut pieces: Vec<[f64; 4]> = Vec::new();
        for i in self.triangles_in(lo, hi) {
            let t = self.mesh.triangle(i);
            if let Some((t0, t1)) = clip_segment(&t, a, b) {
                if t1 - t0 <= 1e-12 {
                    continue;
                }
                let Some([pa, pb, pc]) = plane(&t) else {
                    continue;
                };
                let z = |s: f64| {
                    let p = polygon::lerp(a, b, s);
                    pa * p.x + pb * p.y + pc
                };
                pieces.push([t0 * len, z(t0), t1 * len, z(t1)]);
            }
        }
        pieces.sort_by(|p, q| p[0].total_cmp(&q[0]).then(p[2].total_cmp(&q[2])));
        let mut runs: Vec<ProfileRun> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for p in pieces {
            if p[2] <= end + 1e-9 {
                continue;
            }
            if p[0] > end + 1e-4 || runs.is_empty() {
                runs.push(ProfileRun {
                    points: vec![[p[0], p[1]], [p[2], p[3]]],
                });
            } else {
                let run = runs.last_mut().unwrap();
                let last = run.points.last_mut().unwrap();
                if (p[0] - last[0]).abs() <= 1e-4 {
                    run.points.push([p[2], p[3]]);
                } else {
                    // Overlapping pieces from clipping tolerance: trim.
                    run.points.push([p[2], p[3]]);
                }
            }
            end = p[2];
        }
        for run in &mut runs {
            simplify_collinear(&mut run.points);
        }
        runs
    }

    /// Profile along a polyline; stations accumulate across vertices.
    pub fn profile_along(&self, points: &[PlanPoint]) -> Vec<ProfileRun> {
        let mut out: Vec<ProfileRun> = Vec::new();
        let mut base = 0.0;
        for w in points.windows(2) {
            for mut run in self.section(w[0], w[1]) {
                for p in &mut run.points {
                    p[0] += base;
                }
                if let Some(last) = out.last_mut() {
                    let (lp, fp) = (*last.points.last().unwrap(), run.points[0]);
                    if (lp[0] - fp[0]).abs() < 1e-4 && (lp[1] - fp[1]).abs() < 1e-6 {
                        last.points.extend(run.points.into_iter().skip(1));
                        continue;
                    }
                }
                out.push(run);
            }
            base += w[0].distance(w[1]);
        }
        out
    }

    /// Downhill indicators on a regular grid. Flat samples are flagged.
    pub fn flow_arrows(&self, spacing_cm: f64) -> Vec<FlowArrow> {
        let Some((lo, hi)) = self.bounds() else {
            return Vec::new();
        };
        if !(spacing_cm > 0.0) {
            return Vec::new();
        }
        let nx = ((hi.x - lo.x) / spacing_cm) as usize;
        let ny = ((hi.y - lo.y) / spacing_cm) as usize;
        if nx * ny > 250_000 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for j in 0..=ny {
            for i in 0..=nx {
                let p = PlanPoint::new(
                    lo.x + (i as f64 + 0.5) * spacing_cm,
                    lo.y + (j as f64 + 0.5) * spacing_cm,
                );
                if let Some(slope) = self.slope(p) {
                    out.push(FlowArrow { position: p, slope });
                }
            }
        }
        out
    }
}

pub fn slope_of_plane([a, b, _]: [f64; 3]) -> Slope {
    let grade = a.hypot(b);
    Slope {
        grade,
        downhill: (-b).atan2(-a),
        flat: grade < FLAT_GRADE,
    }
}

fn simplify_collinear(points: &mut Vec<[f64; 2]>) {
    if points.len() < 3 {
        return;
    }
    let mut out = vec![points[0]];
    for i in 1..points.len() - 1 {
        let (a, b, c) = (*out.last().unwrap(), points[i], points[i + 1]);
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross.abs() > 1e-9 * (c[0] - a[0]).abs().max(1.0) {
            out.push(b);
        }
    }
    out.push(*points.last().unwrap());
    *points = out;
}

/// Parameter range of segment `a -> b` inside a plan triangle (Cyrus-Beck).
fn clip_segment(t: &[ElevatedPoint; 3], a: PlanPoint, b: PlanPoint) -> Option<(f64, f64)> {
    let area = polygon::signed_area(&t.map(ElevatedPoint::plan));
    if area.abs() < 1e-12 {
        return None;
    }
    let sign = area.signum();
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let d = (b.x - a.x, b.y - a.y);
    for k in 0..3 {
        let (p, q) = (t[k], t[(k + 1) % 3]);
        // Inward normal of edge p->q for a triangle with orientation `sign`.
        let n = (-(q.y - p.y) * sign, (q.x - p.x) * sign);
        let num = n.0 * (a.x - p.x) + n.1 * (a.y - p.y);
        let den = n.0 * d.0 + n.1 * d.1;
        if den.abs() < 1e-15 {
            if num < -1e-9 {
                return None;
            }
        } else {
            let s = -num / den;
            if den > 0.0 {
                t0 = t0.max(s);
            } else {
                t1 = t1.min(s);
            }
        }
    }
    (t0 < t1).then_some((t0, t1))
}

/// Grade between two points from horizontal run. Zero run is undefined
/// (vertical), never infinite.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grade {
    pub rise: f64,
    pub run: f64,
    pub grade: Option<f64>,
}

pub fn grade_between(a: ElevatedPoint, b: ElevatedPoint) -> Grade {
    let run = a.plan().distance(b.plan());
    let rise = b.z - a.z;
    Grade {
        rise,
        run,
        grade: (run > 1e-9).then(|| rise / run),
    }
}

/// Formats a rise/run value. `None` reads as vertical/undefined.
pub fn format_grade(grade: Option<f64>, unit: SlopeUnit) -> String {
    let Some(g) = grade else {
        return "vertical (undefined grade)".into();
    };
    let g = g.abs();
    match unit {
        SlopeUnit::Percent => format!("{:.1} %", g * 100.0),
        SlopeUnit::Degrees => format!("{:.1}\u{b0}", g.atan().to_degrees()),
        SlopeUnit::RiseToRun if g < 1e-9 => "flat".into(),
        SlopeUnit::RiseToRun => format!("1:{:.2}", 1.0 / g),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_formatting_and_zero_run() {
        assert_eq!(format_grade(Some(-0.15), SlopeUnit::Percent), "15.0 %");
        assert_eq!(format_grade(Some(0.5), SlopeUnit::RiseToRun), "1:2.00");
        assert_eq!(
            grade_between(
                ElevatedPoint::new(1.0, 1.0, 0.0),
                ElevatedPoint::new(1.0, 1.0, 300.0)
            )
            .grade,
            None
        );
        assert!(format_grade(None, SlopeUnit::Degrees).contains("vertical"));
    }
}
