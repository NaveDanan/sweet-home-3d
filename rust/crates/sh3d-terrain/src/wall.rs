//! Strip geometry for steps, retaining walls and graded paths, and the
//! physical retaining wall body.
use serde::{Deserialize, Serialize};
use sh3d_core::ObjectId;
use sh3d_core::terrain::{
    ElevatedPoint, GradePath, PlanPath, PlanPoint, Profile, ProfileInterpolation, RetainingWall,
    Side,
};

use crate::path;

/// A centerline with stations and its left/right offsets at each vertex.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Strip {
    pub centerline: Vec<PlanPoint>,
    pub stations: Vec<f64>,
    pub left: Vec<PlanPoint>,
    pub right: Vec<PlanPoint>,
}

impl Strip {
    pub fn new(path: &PlanPath, width: f64, tolerance: f64, profiles: &[&Profile]) -> Option<Self> {
        let mut centerline = path::approximate(
            &PlanPath {
                closed: false,
                ..path.clone()
            },
            tolerance,
        );
        if centerline.len() < 2 {
            return None;
        }
        let wanted: Vec<f64> = profiles
            .iter()
            .flat_map(|p| p.stations.iter().map(|s| s.station))
            .collect();
        centerline = path::insert_stations(&centerline, &wanted);
        if profiles
            .iter()
            .any(|p| p.interpolation == ProfileInterpolation::Smooth)
        {
            centerline = path::densify(&centerline, 50.0);
        }
        let stations = path::stations(&centerline);
        let half = width * 0.5;
        Some(Self {
            left: path::offset(&centerline, half),
            right: path::offset(&centerline, -half),
            stations,
            centerline,
        })
    }
    pub fn length(&self) -> f64 {
        self.stations.last().copied().unwrap_or(0.0)
    }
    pub fn side(&self, side: Side) -> &[PlanPoint] {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }
    /// Footprint ring: left edge forward, right edge back.
    pub fn footprint(&self) -> Vec<PlanPoint> {
        self.left
            .iter()
            .chain(self.right.iter().rev())
            .copied()
            .collect()
    }
    pub fn elevations(&self, profile: &Profile) -> Vec<f64> {
        self.stations
            .iter()
            .map(|s| profile.elevation_at(*s).unwrap_or(f64::NAN))
            .collect()
    }
}

pub fn elevate(points: &[PlanPoint], z: &[f64]) -> Vec<ElevatedPoint> {
    points
        .iter()
        .zip(z)
        .map(|(p, z)| ElevatedPoint::new(p.x, p.y, *z))
        .collect()
}

/// Derived geometry of one retaining wall control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetainingWallGeometry {
    pub id: ObjectId,
    pub strip: Strip,
    pub retained_side: Side,
    pub top: Vec<f64>,
    pub base: Vec<f64>,
    pub high_ground: Vec<f64>,
    pub low_ground: Vec<f64>,
    /// Outward-wound triangles of the wall body (and cap), plan x/y + elevation.
    pub body: Vec<[ElevatedPoint; 3]>,
    pub color: Option<u32>,
}

impl RetainingWallGeometry {
    pub fn new(id: ObjectId, wall: &RetainingWall, tolerance: f64) -> Option<Self> {
        if !(wall.thickness > 0.0) {
            return None;
        }
        let strip = Strip::new(
            &wall.path,
            wall.thickness,
            tolerance,
            &[&wall.top, &wall.base, &wall.high_ground, &wall.low_ground],
        )?;
        let top = strip.elevations(&wall.top);
        let base = strip.elevations(&wall.base);
        let mut body = prism(&strip.left, &strip.right, &base, &top);
        if let Some(cap) = wall.cap.filter(|c| c.width > 0.0 && c.height > 0.0) {
            let left = path::offset(&strip.centerline, cap.width * 0.5);
            let right = path::offset(&strip.centerline, -cap.width * 0.5);
            let cap_top: Vec<f64> = top.iter().map(|t| t + cap.height).collect();
            body.extend(prism(&left, &right, &top, &cap_top));
        }
        Some(Self {
            high_ground: strip.elevations(&wall.high_ground),
            low_ground: strip.elevations(&wall.low_ground),
            id,
            retained_side: wall.retained_side,
            top,
            base,
            body,
            color: wall.color,
            strip,
        })
    }
    /// Retained height at each station: high ground minus low ground.
    pub fn retained_heights(&self) -> Vec<f64> {
        self.high_ground
            .iter()
            .zip(&self.low_ground)
            .map(|(h, l)| h - l)
            .collect()
    }
    pub fn high_edge(&self) -> &[PlanPoint] {
        self.strip.side(self.retained_side)
    }
    pub fn low_edge(&self) -> &[PlanPoint] {
        self.strip.side(self.retained_side.opposite())
    }
}

/// Closed prism between two offset polylines from `base` to `top`.
fn prism(
    left: &[PlanPoint],
    right: &[PlanPoint],
    base: &[f64],
    top: &[f64],
) -> Vec<[ElevatedPoint; 3]> {
    let n = left.len();
    let mut out = Vec::new();
    let e = |p: PlanPoint, z: f64| ElevatedPoint::new(p.x, p.y, z);
    let mut quad = |q: [ElevatedPoint; 4], outward: [f64; 3]| {
        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            let n = normal(&t);
            let dot = n[0] * outward[0] + n[1] * outward[1] + n[2] * outward[2];
            out.push(if dot < 0.0 { [t[0], t[2], t[1]] } else { t });
        }
    };
    for i in 0..n.saturating_sub(1) {
        let (dx, dy) = (
            left[i + 1].x - left[i].x + right[i + 1].x - right[i].x,
            left[i + 1].y - left[i].y + right[i + 1].y - right[i].y,
        );
        let (lx, ly) = path::left_normal(dx, dy);
        quad(
            [
                e(left[i], base[i]),
                e(left[i + 1], base[i + 1]),
                e(left[i + 1], top[i + 1]),
                e(left[i], top[i]),
            ],
            [lx, ly, 0.0],
        );
        quad(
            [
                e(right[i], base[i]),
                e(right[i + 1], base[i + 1]),
                e(right[i + 1], top[i + 1]),
                e(right[i], top[i]),
            ],
            [-lx, -ly, 0.0],
        );
        quad(
            [
                e(left[i], top[i]),
                e(right[i], top[i]),
                e(right[i + 1], top[i + 1]),
                e(left[i + 1], top[i + 1]),
            ],
            [0.0, 0.0, 1.0],
        );
        quad(
            [
                e(left[i], base[i]),
                e(right[i], base[i]),
                e(right[i + 1], base[i + 1]),
                e(left[i + 1], base[i + 1]),
            ],
            [0.0, 0.0, -1.0],
        );
    }
    if n >= 2 {
        for (i, j, sign) in [(0, 1, -1.0), (n - 1, n - 2, -1.0)] {
            let (dx, dy) = (left[j].x - left[i].x, left[j].y - left[i].y);
            quad(
                [
                    e(left[i], base[i]),
                    e(right[i], base[i]),
                    e(right[i], top[i]),
                    e(left[i], top[i]),
                ],
                [dx * sign, dy * sign, 0.0],
            );
        }
    }
    out
}

pub fn normal(t: &[ElevatedPoint; 3]) -> [f64; 3] {
    let u = [t[1].x - t[0].x, t[1].y - t[0].y, t[1].z - t[0].z];
    let v = [t[2].x - t[0].x, t[2].y - t[0].y, t[2].z - t[0].z];
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
    [n[0] / len, n[1] / len, n[2] / len]
}

/// Derived geometry of a grade line or driveway/path control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathGeometry {
    pub id: ObjectId,
    pub strip: Strip,
    pub center_z: Vec<f64>,
    pub left_z: Vec<f64>,
    pub right_z: Vec<f64>,
    pub width: f64,
}

impl PathGeometry {
    pub fn new(id: ObjectId, path: &GradePath, tolerance: f64) -> Option<Self> {
        let strip = Strip::new(
            &path.centerline,
            path.width.max(0.0),
            tolerance,
            &[&path.profile],
        )?;
        let center_z = strip.elevations(&path.profile);
        let half_rise = path.crossfall * path.width.max(0.0) * 0.5;
        Some(Self {
            left_z: center_z.iter().map(|z| z + half_rise).collect(),
            right_z: center_z.iter().map(|z| z - half_rise).collect(),
            center_z,
            width: path.width.max(0.0),
            id,
            strip,
        })
    }
    /// Local grade of each centerline segment (rise/run), `None` for zero run.
    pub fn local_grades(&self) -> Vec<Option<f64>> {
        (0..self.strip.stations.len().saturating_sub(1))
            .map(|i| {
                let run = self.strip.stations[i + 1] - self.strip.stations[i];
                (run > 1e-9).then(|| (self.center_z[i + 1] - self.center_z[i]) / run)
            })
            .collect()
    }
    /// Overall rise over horizontal run, `None` for zero length.
    pub fn average_grade(&self) -> Option<f64> {
        let run = self.strip.length();
        let (first, last) = (self.center_z.first()?, self.center_z.last()?);
        (run > 1e-9).then(|| (last - first) / run)
    }
}
