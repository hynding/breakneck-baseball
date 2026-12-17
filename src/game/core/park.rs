//! Park zones — the shapes a batted ball can run into, and what each one
//! means when it does.
//!
//! A [`FieldSpec`](crate::game::variant::FieldSpec) with no zones keeps the
//! classic model: a symmetric fair wedge and a radial fence
//! ([`crate::game::rules::fence_at`]). A park that lists zones (the front
//! yard's houses and backyards) calls its home runs from the zones instead:
//! the predicted flight is traced through them, and the first one the ball
//! touches on the fly decides ([`crate::game::rules::trace_flight`]). A
//! *solid* zone also gets a collider, so the live ball bounces off it, and a
//! flight prediction stops where it hits one.
//!
//! Every zone is a vertical prism: a footprint polygon on the ground
//! (world X/Z, home plate at the origin) between two heights. Pure data and
//! pure geometry — no ECS, no randomness.

use bevy::math::{Vec2, Vec3};
use bevy::prelude::Reflect;

/// What the ball touching a zone on the fly means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum ZoneOutcome {
    /// A home run when the touch is in fair territory (a roof, a backyard).
    HomeRun,
    /// Nothing is called: the ball stays live (a hedge, a parked car).
    /// Only meaningful on a solid zone, which the ball caroms off.
    InPlay,
}

/// A named vertical prism in the park.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct Zone {
    /// For logs and the debug panel ("Neighbour's roof").
    pub name: String,
    /// Ground outline (world X, Z) in order around the edge. Must be convex
    /// when `solid` — the collider is the footprint's convex hull.
    pub footprint: Vec<Vec2>,
    /// Bottom of the prism (metres).
    pub y_min: f32,
    /// Top of the prism (metres).
    pub y_max: f32,
    /// What a touch on the fly means.
    pub outcome: ZoneOutcome,
    /// Whether the ball physically hits it (a collider is spawned) — a
    /// house. Non-solid zones are areas: a backyard past the houses.
    pub solid: bool,
}

/// Where a traced flight first touched a zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneHit {
    /// Index into the park's zone list.
    pub zone: usize,
    /// The touch point.
    pub pos: Vec3,
    /// Seconds after the trace began.
    pub time: f32,
}

impl Zone {
    /// An axis-aligned box on the ground: `center` is its footprint centre
    /// (y ignored), `size` its full width (X), height (Y) and depth (Z).
    pub fn block(
        name: impl Into<String>,
        center: Vec3,
        size: Vec3,
        outcome: ZoneOutcome,
        solid: bool,
    ) -> Zone {
        let (hx, hz) = (size.x / 2.0, size.z / 2.0);
        let c = Vec2::new(center.x, center.z);
        Zone {
            name: name.into(),
            footprint: vec![
                c + Vec2::new(-hx, -hz),
                c + Vec2::new(hx, -hz),
                c + Vec2::new(hx, hz),
                c + Vec2::new(-hx, hz),
            ],
            y_min: 0.0,
            y_max: size.y,
            outcome,
            solid,
        }
    }

    /// Whether `p` is inside the prism (boundary counts).
    pub fn contains(&self, p: Vec3) -> bool {
        p.y >= self.y_min && p.y <= self.y_max && in_polygon(Vec2::new(p.x, p.z), &self.footprint)
    }

    /// The first fraction `t` in `[0, 1]` along the segment `a → b` that lies
    /// in the prism, or `None` if the segment misses it. Exact for any simple
    /// footprint: a thin fence a fast ball steps clean over in one tick is
    /// still caught, because the segment is tested against every wall and
    /// both caps, not just its endpoints.
    pub fn segment_entry(&self, a: Vec3, b: Vec3) -> Option<f32> {
        if self.contains(a) {
            return Some(0.0);
        }
        let d = b - a;
        let mut best: Option<f32> = None;
        let mut take = |t: f32| {
            if (0.0..=1.0).contains(&t) && best.is_none_or(|b| t < b) {
                best = Some(t);
            }
        };
        // Side walls: the segment's ground track crossing a footprint edge
        // at a height inside the slab.
        let (a2, d2) = (Vec2::new(a.x, a.z), Vec2::new(d.x, d.z));
        let n = self.footprint.len();
        for i in 0..n {
            let p = self.footprint[i];
            let e = self.footprint[(i + 1) % n] - p;
            let denom = cross(d2, e);
            if denom.abs() < 1e-9 {
                continue;
            }
            let w = p - a2;
            let t = cross(w, e) / denom;
            let u = cross(w, d2) / denom;
            if (0.0..=1.0).contains(&u) {
                let y = a.y + d.y * t;
                if y >= self.y_min && y <= self.y_max {
                    take(t);
                }
            }
        }
        // Top and bottom caps: crossing the slab's plane inside the outline.
        if d.y.abs() > 1e-9 {
            for plane in [self.y_min, self.y_max] {
                let t = (plane - a.y) / d.y;
                if (0.0..=1.0).contains(&t) {
                    let q = a + d * t;
                    if in_polygon(Vec2::new(q.x, q.z), &self.footprint) {
                        take(t);
                    }
                }
            }
        }
        best
    }

    /// Footprint centre (vertex average) — where a collider is anchored.
    pub fn centroid(&self) -> Vec2 {
        self.footprint.iter().copied().sum::<Vec2>() / self.footprint.len().max(1) as f32
    }
}

/// The first zone the segment `a → b` touches, as `(zone index, fraction)`.
pub fn first_entry(zones: &[Zone], a: Vec3, b: Vec3) -> Option<(usize, f32)> {
    zones
        .iter()
        .enumerate()
        .filter_map(|(i, z)| z.segment_entry(a, b).map(|t| (i, t)))
        .min_by(|x, y| x.1.total_cmp(&y.1))
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Even-odd point-in-polygon, with points on an edge counted inside.
fn in_polygon(p: Vec2, poly: &[Vec2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        // On the edge: within the segment's box and collinear.
        let e = b - a;
        if cross(e, p - a).abs() <= 1e-4 * e.length().max(1.0)
            && p.x >= a.x.min(b.x) - 1e-4
            && p.x <= a.x.max(b.x) + 1e-4
            && p.y >= a.y.min(b.y) - 1e-4
            && p.y <= a.y.max(b.y) + 1e-4
        {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "park.test.rs"]
mod tests;
