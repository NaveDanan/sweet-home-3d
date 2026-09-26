//! A home's land boundary, in plan centimetres and radians.
use crate::{Home, HomePieceOfFurniture, ObjectId, PropertyValue};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SITE_ADVISORY_DISMISSED: &str = "sh3d.site.advisory-dismissed";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub depth: f32,
    pub angle: f32,
    pub visible: bool,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            id: ObjectId::generated("site"),
            properties: BTreeMap::new(),
            x: 0.0,
            y: 0.0,
            width: 2000.0,
            depth: 3000.0,
            angle: 0.0,
            visible: true,
        }
    }
}

impl Site {
    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.width, self.depth, self.angle]
            .iter()
            .all(|v| v.is_finite())
            && self.width > 0.0
            && self.depth > 0.0
    }
    pub fn area_cm2(&self) -> f32 {
        self.width * self.depth
    }
    pub fn local_point(&self, point: Vec2) -> Vec2 {
        Vec2::from_angle(-self.angle).rotate(point - Vec2::new(self.x, self.y))
    }
    pub fn world_point(&self, point: Vec2) -> Vec2 {
        Vec2::from_angle(self.angle).rotate(point) + Vec2::new(self.x, self.y)
    }
    pub fn corners(&self) -> [Vec2; 4] {
        let h = Vec2::new(self.width, self.depth) * 0.5;
        [
            Vec2::new(-h.x, -h.y),
            Vec2::new(h.x, -h.y),
            h,
            Vec2::new(-h.x, h.y),
        ]
        .map(|p| self.world_point(p))
    }
    pub fn contains(&self, point: Vec2) -> bool {
        let p = self.local_point(point).abs();
        p.x <= self.width * 0.5 + 0.001 && p.y <= self.depth * 0.5 + 0.001
    }
    /// Includes touching, straddling, and polygons enclosing the entire Site.
    pub fn intersects_polygon(&self, points: &[Vec2]) -> bool {
        if points.is_empty() {
            return false;
        }
        let corners = self.corners();
        let min = corners
            .iter()
            .copied()
            .fold(Vec2::splat(f32::INFINITY), Vec2::min);
        let max = corners
            .iter()
            .copied()
            .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
        let pmin = points
            .iter()
            .copied()
            .fold(Vec2::splat(f32::INFINITY), Vec2::min);
        let pmax = points
            .iter()
            .copied()
            .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
        if pmax.x < min.x || pmin.x > max.x || pmax.y < min.y || pmin.y > max.y {
            return false;
        }
        if points.iter().any(|p| self.contains(*p)) {
            return true;
        }
        let local: Vec<_> = points.iter().map(|p| self.local_point(*p)).collect();
        let h = Vec2::new(self.width, self.depth) * 0.5;
        for i in 0..local.len() {
            let a = local[i];
            let b = local[(i + 1) % local.len()];
            let d = b - a;
            let mut lo: f32 = 0.0;
            let mut hi: f32 = 1.0;
            for axis in 0..2 {
                if d[axis].abs() < 1e-7 {
                    if a[axis].abs() > h[axis] {
                        hi = -1.0;
                        break;
                    }
                } else {
                    let t1 = (-h[axis] - a[axis]) / d[axis];
                    let t2 = (h[axis] - a[axis]) / d[axis];
                    lo = lo.max(t1.min(t2));
                    hi = hi.min(t1.max(t2));
                }
            }
            if lo <= hi {
                return true;
            }
        }
        let mut inside = false;
        for i in 0..local.len() {
            let a = local[i];
            let b = local[(i + 1) % local.len()];
            if (a.y > 0.0) != (b.y > 0.0) && 0.0 < (b.x - a.x) * (-a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }
    pub fn fitted(home: &Home) -> Self {
        let mut points = Vec::new();
        for wall in &home.walls {
            points.extend(home.wall_plan_points(wall));
        }
        for room in &home.rooms {
            points.extend(&room.points);
        }
        fn furniture(pieces: &[HomePieceOfFurniture], points: &mut Vec<Vec2>) {
            for p in pieces {
                points.extend(p.points());
                furniture(&p.children, points);
            }
        }
        furniture(&home.furniture, &mut points);
        if points.is_empty() {
            return Self::default();
        }
        let min = points
            .iter()
            .copied()
            .fold(Vec2::splat(f32::INFINITY), Vec2::min);
        let max = points
            .iter()
            .copied()
            .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
        let center = (min + max) * 0.5;
        Self {
            x: center.x,
            y: center.y,
            width: (max.x - min.x + 1000.0).max(100.0),
            depth: (max.y - min.y + 1000.0).max(100.0),
            ..Self::default()
        }
    }
    /// All descendants inherit their top-level furniture group's classification.
    pub fn off_site_ids(&self, home: &Home) -> BTreeSet<ObjectId> {
        let mut ids = BTreeSet::new();
        for w in &home.walls {
            if !self.intersects_polygon(&home.wall_plan_points(w)) {
                ids.insert(w.id.clone());
            }
        }
        for r in &home.rooms {
            if !self.intersects_polygon(&r.points) {
                ids.insert(r.id.clone());
            }
        }
        fn intersects(site: &Site, p: &HomePieceOfFurniture) -> bool {
            if p.children.is_empty() {
                site.intersects_polygon(&p.points())
            } else {
                p.children.iter().any(|child| intersects(site, child))
            }
        }
        fn collect(p: &HomePieceOfFurniture, ids: &mut BTreeSet<ObjectId>) {
            ids.insert(p.id.clone());
            for c in &p.children {
                collect(c, ids);
            }
        }
        for p in &home.furniture {
            if !intersects(self, p) {
                collect(p, &mut ids);
            }
        }
        ids
    }
}

impl Home {
    pub fn off_site_ids(&self) -> BTreeSet<ObjectId> {
        self.site
            .as_ref()
            .filter(|s| s.is_valid())
            .map(|s| s.off_site_ids(self))
            .unwrap_or_default()
    }
    /// A presentation snapshot. The editable home and its plan stay intact.
    pub fn on_site_home(&self) -> Self {
        let off = self.off_site_ids();
        let mut home = self.clone();
        home.walls.retain(|p| !off.contains(&p.id));
        home.rooms.retain(|p| !off.contains(&p.id));
        home.furniture.retain(|p| !off.contains(&p.id));
        home
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn site_rotated_intersection_handles_crossing_enclosing_and_outside_polygons() {
        let site = Site {
            width: 100.0,
            depth: 100.0,
            angle: std::f32::consts::FRAC_PI_4,
            ..Site::default()
        };
        assert!(site.intersects_polygon(&[
            Vec2::new(-200.0, -1.0),
            Vec2::new(200.0, -1.0),
            Vec2::new(200.0, 1.0),
            Vec2::new(-200.0, 1.0)
        ]));
        assert!(site.intersects_polygon(&[
            Vec2::splat(-200.0),
            Vec2::new(200.0, -200.0),
            Vec2::splat(200.0),
            Vec2::new(-200.0, 200.0)
        ]));
        assert!(!site.intersects_polygon(&[
            Vec2::splat(65.0),
            Vec2::new(69.0, 65.0),
            Vec2::splat(69.0)
        ]));
        assert!(site.contains(site.corners()[0]));
    }
}
