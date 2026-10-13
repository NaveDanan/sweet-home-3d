//! Constrained TIN construction with explicit conflict reporting.
use std::collections::HashMap;

use geo::{BooleanOps, MultiPolygon};
use sh3d_core::ObjectId;
use sh3d_core::terrain::{ElevatedPoint, PlanPoint};
use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2, Triangulation};

use crate::issue::{IssueCode, TerrainIssue};
use crate::polygon;
use crate::surface::{TerrainMesh, plane, quant};

/// Elevation agreement tolerance: 1 mm.
pub const Z_TOLERANCE_CM: f64 = 0.1;

#[derive(Clone, Copy, Debug)]
struct TinVertex {
    p: Point2<f64>,
    z: f64,
}

impl HasPosition for TinVertex {
    type Scalar = f64;
    fn position(&self) -> Point2<f64> {
        self.p
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VertexKind {
    Survey,
    Constraint,
}

#[derive(Clone, Debug)]
struct Vtx {
    p: PlanPoint,
    z: f64,
    owner: ObjectId,
    kind: VertexKind,
}

#[derive(Clone, Debug)]
struct Seg {
    a: usize,
    b: usize,
    owner: ObjectId,
}

/// A polygon whose interior elevation is fixed by a surface; foreign
/// vertices inside it must agree with that surface.
pub(crate) struct HardRegion {
    pub ring: Vec<PlanPoint>,
    pub owner: ObjectId,
    pub elevation: Box<dyn Fn(PlanPoint) -> f64 + Send + Sync>,
}

#[derive(Default)]
pub(crate) struct TinBuilder {
    vertices: Vec<Vtx>,
    index: HashMap<(i64, i64), usize>,
    segments: Vec<Seg>,
    holes: Vec<Vec<PlanPoint>>,
    hard_regions: Vec<HardRegion>,
    pub issues: Vec<TerrainIssue>,
}

impl TinBuilder {
    pub fn add_point(
        &mut self,
        p: PlanPoint,
        z: f64,
        owner: &ObjectId,
        kind: VertexKind,
    ) -> Option<usize> {
        if !p.is_finite() || !z.is_finite() {
            self.issues.push(
                TerrainIssue::error(
                    IssueCode::NonFinite,
                    "A terrain input has a non-finite coordinate or elevation.",
                )
                .with_objects([owner.clone()]),
            );
            return None;
        }
        let key = (quant(p.x), quant(p.y));
        if let Some(&i) = self.index.get(&key) {
            let existing = &self.vertices[i];
            if (existing.z - z).abs() > Z_TOLERANCE_CM {
                self.issues.push(
                    TerrainIssue::error(
                        IssueCode::ConflictingElevation,
                        format!(
                            "Two inputs give different elevations at the same plan position ({:.3} m and {:.3} m). Correct or disable one; conflicting measurements are never averaged.",
                            existing.z / 100.0,
                            z / 100.0
                        ),
                    )
                    .with_objects([existing.owner.clone(), owner.clone()])
                    .at(p),
                );
            } else if kind == VertexKind::Survey
                && existing.kind == VertexKind::Survey
                && existing.owner != *owner
            {
                self.issues.push(
                    TerrainIssue::warning(
                        IssueCode::DuplicatePoint,
                        "Duplicate survey point ignored.",
                    )
                    .with_objects([existing.owner.clone(), owner.clone()])
                    .at(p),
                );
            }
            return Some(i);
        }
        self.vertices.push(Vtx {
            p,
            z,
            owner: owner.clone(),
            kind,
        });
        self.index.insert(key, self.vertices.len() - 1);
        Some(self.vertices.len() - 1)
    }

    /// Adds a constraint polyline whose vertices carry elevations.
    pub fn add_polyline(&mut self, points: &[ElevatedPoint], closed: bool, owner: &ObjectId) {
        let ids: Vec<usize> = points
            .iter()
            .filter_map(|p| self.add_point(p.plan(), p.z, owner, VertexKind::Constraint))
            .collect();
        if ids.len() != points.len() {
            return;
        }
        let n = ids.len();
        let count = if closed && n > 2 {
            n
        } else {
            n.saturating_sub(1)
        };
        for i in 0..count {
            let (a, b) = (ids[i], ids[(i + 1) % n]);
            if a != b {
                self.segments.push(Seg {
                    a,
                    b,
                    owner: owner.clone(),
                });
            }
        }
    }

    /// A closed region with no ground. Its outline must also be added as
    /// constraints so no triangle straddles it.
    pub fn add_hole(&mut self, ring: Vec<PlanPoint>) {
        self.holes.push(ring);
    }

    pub fn add_hard_region(&mut self, region: HardRegion) {
        self.hard_regions.push(region);
    }

    fn check_hard_regions(&mut self) {
        for region in &self.hard_regions {
            for v in &self.vertices {
                if v.owner == region.owner || !polygon::contains(&region.ring, v.p) {
                    continue;
                }
                let expected = (region.elevation)(v.p);
                if (expected - v.z).abs() > Z_TOLERANCE_CM {
                    self.issues.push(
                        TerrainIssue::error(
                            IssueCode::IncompatibleConstraints,
                            format!(
                                "An input at {:.3} m lies inside an exact grade at {:.3} m. Move it, disable it, or change one of the elevations.",
                                v.z / 100.0,
                                expected / 100.0
                            ),
                        )
                        .with_objects([region.owner.clone(), v.owner.clone()])
                        .at(v.p),
                    );
                }
            }
        }
    }

    /// Splits constraints at mutual crossings and at vertices lying on them,
    /// reporting crossings whose elevations disagree.
    fn split_segments(&mut self) {
        if self.segments.is_empty() {
            return;
        }
        let Some(grid) = SegmentGrid::new(&self.vertices, &self.segments) else {
            return;
        };
        let mut splits: Vec<Vec<(f64, usize)>> = vec![Vec::new(); self.segments.len()];
        let seg_z = |v: &[Vtx], s: &Seg, t: f64| v[s.a].z + (v[s.b].z - v[s.a].z) * t;
        // Proper crossings.
        for (i, j) in grid.pairs() {
            let (si, sj) = (&self.segments[i], &self.segments[j]);
            if si.a == sj.a || si.a == sj.b || si.b == sj.a || si.b == sj.b {
                continue;
            }
            let v = &self.vertices;
            let Some((t, u)) =
                polygon::segment_intersection(v[si.a].p, v[si.b].p, v[sj.a].p, v[sj.b].p)
            else {
                continue;
            };
            let inner = |x: f64| x > 1e-9 && x < 1.0 - 1e-9;
            if !(inner(t) && inner(u)) {
                continue;
            }
            let p = polygon::lerp(v[si.a].p, v[si.b].p, t);
            let (zi, zj) = (seg_z(v, si, t), seg_z(v, sj, u));
            if (zi - zj).abs() > Z_TOLERANCE_CM {
                let issue = TerrainIssue::error(
                    IssueCode::CrossingConstraints,
                    format!(
                        "Two constraint lines cross with different elevations ({:.3} m and {:.3} m). Edit, move or disable one so they agree where they cross.",
                        zi / 100.0,
                        zj / 100.0
                    ),
                )
                .with_objects([si.owner.clone(), sj.owner.clone()])
                .at(p);
                self.issues.push(issue);
                continue;
            }
            let owner = si.owner.clone();
            if let Some(k) = self.add_point(p, zi, &owner, VertexKind::Constraint) {
                splits[i].push((t, k));
                splits[j].push((u, k));
            }
        }
        // Vertices on segment interiors (T-junctions and collinear overlaps).
        let grid = SegmentGrid::new(&self.vertices, &self.segments).unwrap();
        for k in 0..self.vertices.len() {
            let p = self.vertices[k].p;
            for i in grid.near(p) {
                let s = &self.segments[i];
                if s.a == k || s.b == k {
                    continue;
                }
                let (a, b) = (self.vertices[s.a].p, self.vertices[s.b].p);
                if crate::path::segment_distance(p, a, b) > 1e-6 {
                    continue;
                }
                let len2 = (b.x - a.x).powi(2) + (b.y - a.y).powi(2);
                let t = ((p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y)) / len2;
                if t <= 1e-9 || t >= 1.0 - 1e-9 {
                    continue;
                }
                let z = seg_z(&self.vertices, s, t);
                if (z - self.vertices[k].z).abs() > Z_TOLERANCE_CM {
                    self.issues.push(
                        TerrainIssue::error(
                            IssueCode::ConflictingElevation,
                            format!(
                                "A point at {:.3} m lies on a line at {:.3} m.",
                                self.vertices[k].z / 100.0,
                                z / 100.0
                            ),
                        )
                        .with_objects([s.owner.clone(), self.vertices[k].owner.clone()])
                        .at(p),
                    );
                } else if !splits[i].iter().any(|(_, v)| *v == k) {
                    splits[i].push((t, k));
                }
            }
        }
        let mut segments = Vec::with_capacity(self.segments.len());
        for (s, mut cuts) in self.segments.drain(..).zip(splits) {
            cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = s.a;
            for (_, k) in cuts {
                if k != prev {
                    segments.push(Seg {
                        a: prev,
                        b: k,
                        owner: s.owner.clone(),
                    });
                    prev = k;
                }
            }
            if prev != s.b {
                segments.push(Seg {
                    a: prev,
                    b: s.b,
                    owner: s.owner.clone(),
                });
            }
        }
        segments.sort_by_key(|s| (s.a.min(s.b), s.a.max(s.b)));
        segments.dedup_by_key(|s| (s.a.min(s.b), s.a.max(s.b)));
        self.segments = segments;
    }

    /// Triangulates. Triangles outside `keep` (when given) or inside a hole
    /// are discarded. Returns errors instead of a plausible wrong surface.
    pub fn build(
        mut self,
        keep: Option<&MultiPolygon<f64>>,
    ) -> Result<(TerrainMesh, Vec<TerrainIssue>), Vec<TerrainIssue>> {
        self.check_hard_regions();
        self.split_segments();
        if self.issues.iter().any(TerrainIssue::is_error) {
            return Err(self.issues);
        }
        if self.vertices.len() < 3 {
            self.issues.push(TerrainIssue::error(
                IssueCode::InsufficientCoverage,
                "At least three points with elevations are needed to build terrain.",
            ));
            return Err(self.issues);
        }
        let verts: Vec<TinVertex> = self
            .vertices
            .iter()
            .map(|v| TinVertex {
                p: Point2::new(v.p.x, v.p.y),
                z: v.z,
            })
            .collect();
        let edges: Vec<[usize; 2]> = self.segments.iter().map(|s| [s.a, s.b]).collect();
        let mut conflicts = Vec::new();
        let cdt = match ConstrainedDelaunayTriangulation::<TinVertex>::try_bulk_load_cdt(
            verts,
            edges,
            |e| conflicts.push(e),
        ) {
            Ok(cdt) => cdt,
            Err(error) => {
                self.issues.push(TerrainIssue::error(
                    IssueCode::DegenerateGeometry,
                    format!("Terrain triangulation failed: {error:?}."),
                ));
                return Err(self.issues);
            }
        };
        for [a, b] in conflicts {
            let owners = self
                .segments
                .iter()
                .filter(|s| (s.a == a && s.b == b) || (s.a == b && s.b == a));
            self.issues.push(
                TerrainIssue::error(
                    IssueCode::CrossingConstraints,
                    "Two constraint lines overlap or cross.",
                )
                .with_objects(owners.map(|s| s.owner.clone()))
                .at(self.vertices[a].p),
            );
        }
        if self.issues.iter().any(TerrainIssue::is_error) {
            return Err(self.issues);
        }
        let mut triangles = Vec::new();
        for face in cdt.inner_faces() {
            let t = face.vertices().map(|v| {
                let d = v.data();
                ElevatedPoint::new(d.p.x, d.p.y, d.z)
            });
            let c = PlanPoint::new(
                (t[0].x + t[1].x + t[2].x) / 3.0,
                (t[0].y + t[1].y + t[2].y) / 3.0,
            );
            if keep.is_some_and(|k| !polygon::multi_contains(k, c)) {
                continue;
            }
            if self
                .holes
                .iter()
                .any(|h| polygon::contains(h, c) && !polygon::on_ring(h, c))
            {
                continue;
            }
            triangles.push(t);
        }
        let mesh = TerrainMesh::welded(triangles);
        if mesh.triangles.is_empty() {
            self.issues.push(TerrainIssue::error(
                IssueCode::InsufficientCoverage,
                "The terrain inputs don't enclose any area (are all points on one line?).",
            ));
            return Err(self.issues);
        }
        Ok((mesh, self.issues))
    }
}

struct SegmentGrid {
    origin: PlanPoint,
    cell: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<usize>>,
}

impl SegmentGrid {
    fn new(vertices: &[Vtx], segments: &[Seg]) -> Option<Self> {
        let pts: Vec<ElevatedPoint> = vertices
            .iter()
            .map(|v| ElevatedPoint::new(v.p.x, v.p.y, 0.0))
            .collect();
        let (lo, hi) = crate::surface::bounds(&pts)?;
        let n = segments.len().max(1) as f64;
        let cell = (((hi.x - lo.x) * (hi.y - lo.y)).max(1.0) / n)
            .sqrt()
            .max(1.0);
        let cols = (((hi.x - lo.x) / cell) as usize + 1).min(1024);
        let rows = (((hi.y - lo.y) / cell) as usize + 1).min(1024);
        let cell = cell
            .max((hi.x - lo.x) / cols as f64)
            .max((hi.y - lo.y) / rows as f64)
            * 1.0001;
        let mut grid = Self {
            origin: lo,
            cell,
            cols,
            rows,
            cells: vec![Vec::new(); cols * rows],
        };
        for (i, s) in segments.iter().enumerate() {
            let (a, b) = (vertices[s.a].p, vertices[s.b].p);
            let (c0, r0) = grid.cell_of(PlanPoint::new(a.x.min(b.x), a.y.min(b.y)));
            let (c1, r1) = grid.cell_of(PlanPoint::new(a.x.max(b.x), a.y.max(b.y)));
            for r in r0..=r1 {
                for c in c0..=c1 {
                    grid.cells[r * cols + c].push(i);
                }
            }
        }
        Some(grid)
    }
    fn cell_of(&self, p: PlanPoint) -> (usize, usize) {
        (
            ((p.x - self.origin.x) / self.cell)
                .floor()
                .clamp(0.0, (self.cols - 1) as f64) as usize,
            ((p.y - self.origin.y) / self.cell)
                .floor()
                .clamp(0.0, (self.rows - 1) as f64) as usize,
        )
    }
    fn pairs(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for cell in &self.cells {
            for x in 0..cell.len() {
                for y in x + 1..cell.len() {
                    out.push((cell[x].min(cell[y]), cell[x].max(cell[y])));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
    fn near(&self, p: PlanPoint) -> Vec<usize> {
        let (c, r) = self.cell_of(p);
        let mut out = Vec::new();
        for rr in r.saturating_sub(1)..=(r + 1).min(self.rows - 1) {
            for cc in c.saturating_sub(1)..=(c + 1).min(self.cols - 1) {
                out.extend_from_slice(&self.cells[rr * self.cols + cc]);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Clips mesh triangles against a region, keeping the inside or outside.
/// New vertices lie on each triangle's own plane, so the surface is unchanged.
pub(crate) fn clip_mesh(
    mesh: &TerrainMesh,
    region: &MultiPolygon<f64>,
    keep_inside: bool,
) -> Vec<[ElevatedPoint; 3]> {
    let rings = polygon::all_rings(region);
    let edges: Vec<(PlanPoint, PlanPoint)> = rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .collect();
    let mut out = Vec::with_capacity(mesh.triangles.len());
    for i in 0..mesh.triangles.len() {
        let t = mesh.triangle(i);
        let plan = t.map(ElevatedPoint::plan);
        let lo = PlanPoint::new(
            plan.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            plan.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
        );
        let hi = PlanPoint::new(
            plan.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            plan.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        );
        let crosses = edges.iter().any(|(a, b)| {
            a.x.min(b.x) <= hi.x
                && a.x.max(b.x) >= lo.x
                && a.y.min(b.y) <= hi.y
                && a.y.max(b.y) >= lo.y
        });
        if !crosses {
            let c = PlanPoint::new(
                (plan[0].x + plan[1].x + plan[2].x) / 3.0,
                (plan[0].y + plan[1].y + plan[2].y) / 3.0,
            );
            if polygon::multi_contains(region, c) == keep_inside {
                out.push(t);
            }
            continue;
        }
        let Some([a, b, c]) = plane(&t) else { continue };
        let tri = MultiPolygon(vec![polygon::to_geo(&plan)]);
        let pieces = if keep_inside {
            tri.intersection(region)
        } else {
            tri.difference(region)
        };
        for poly in &pieces.0 {
            for p in polygon::triangulate(poly) {
                out.push(p.map(|q| ElevatedPoint::new(q.x, q.y, a * q.x + b * q.y + c)));
            }
        }
    }
    out
}
