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

use std::sync::OnceLock;

use bevy::math::{Vec2, Vec3};
use bevy::prelude::Reflect;
use serde::{Deserialize, Serialize};

/// What the ball touching a zone on the fly means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub enum ZoneOutcome {
    /// A home run when the touch is in fair territory (a roof, a backyard).
    HomeRun,
    /// Nothing is called: the ball stays live (a hedge, a parked car).
    /// Only meaningful on a solid zone, which the ball caroms off.
    InPlay,
}

/// A named vertical prism in the park.
#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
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
    /// Ground the defense may not stand on even though nothing solid is
    /// there: the fenced yard the runners circle, which the fielders play
    /// around. Solid zones that reach the ground keep fielders out anyway.
    #[serde(default)]
    pub fielders_out: bool,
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
            fielders_out: false,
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

// ── Props: what a park file draws ─────────────────────────────────────────────

/// A piece of park scenery from a park file. Each prop that names a `zone`
/// outcome also becomes a solid [`Zone`] of exactly its shape
/// ([`Prop::zone`]), so what is drawn is what the ball hits.
#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
pub enum Prop {
    /// A painted box: a house's walls, a roof, a door. `at` is the centre
    /// of its footprint, at the height of its bottom face.
    Block {
        name: String,
        at: Vec3,
        size: Vec3,
        color: (f32, f32, f32),
        #[serde(default)]
        zone: Option<ZoneOutcome>,
    },
    /// A white picket fence along the ground from `from` to `to` (x, z).
    PicketFence {
        name: String,
        from: Vec2,
        to: Vec2,
        height: f32,
        #[serde(default)]
        zone: Option<ZoneOutcome>,
    },
    /// A fence post: the yard's corner posts, which are its bases.
    Post {
        name: String,
        at: Vec2,
        height: f32,
        #[serde(default)]
        zone: Option<ZoneOutcome>,
    },
    /// A street tree (trunk and canopy), `scale` × the standard size.
    Tree { at: Vec2, scale: f32 },
}

/// Half the thickness of a picket fence's zone (m).
pub const PICKET_HALF_THICKNESS: f32 = 0.06;
/// Half the width of a fence post (m).
pub const POST_HALF_WIDTH: f32 = 0.08;

impl Prop {
    /// The solid zone this prop stands for, when it names an outcome.
    pub fn zone(&self) -> Option<Zone> {
        match self {
            Prop::Block {
                name,
                at,
                size,
                zone: Some(outcome),
                ..
            } => {
                let mut z = Zone::block(name.clone(), *at, *size, *outcome, true);
                z.y_min = at.y;
                z.y_max = at.y + size.y;
                Some(z)
            }
            Prop::PicketFence {
                name,
                from,
                to,
                height,
                zone: Some(outcome),
            } => {
                let along = (*to - *from).normalize_or_zero();
                let side = Vec2::new(-along.y, along.x) * PICKET_HALF_THICKNESS;
                Some(Zone {
                    name: name.clone(),
                    footprint: vec![*from - side, *to - side, *to + side, *from + side],
                    y_min: 0.0,
                    y_max: *height,
                    outcome: *outcome,
                    solid: true,
                    fielders_out: false,
                })
            }
            Prop::Post {
                name,
                at,
                height,
                zone: Some(outcome),
            } => Some(Zone::block(
                name.clone(),
                Vec3::new(at.x, 0.0, at.y),
                Vec3::new(POST_HALF_WIDTH * 2.0, *height, POST_HALF_WIDTH * 2.0),
                *outcome,
                true,
            )),
            _ => None,
        }
    }
}

// ── Roads: where the cars drive ───────────────────────────────────────────────

/// A street across the park that cars now and then drive along (+X or −X),
/// knocking down any fielder standing in the lane (`present::traffic`).
#[derive(Clone, Copy, Debug, PartialEq, Reflect, Serialize, Deserialize)]
pub struct Road {
    /// The road's centre line, at this z.
    pub z: f32,
    /// Half the lane width each side of the centre line (m).
    pub half_width: f32,
    /// Cars enter and leave at ±this x.
    pub half_length: f32,
    /// Car speed (m/s).
    pub speed: f32,
    /// Average seconds between cars.
    pub mean_gap_secs: f32,
    /// Seconds a knocked-down player stays out of the play.
    pub stun_secs: f32,
}

// ── Park files ────────────────────────────────────────────────────────────────

/// Rule changes a park file makes to the Standard [`Ruleset`]
/// (`crate::game::variant::Ruleset`); every field left out keeps Standard's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleOverrides {
    #[serde(default)]
    pub innings: Option<u32>,
    #[serde(default)]
    pub peg_outs: Option<bool>,
    #[serde(default)]
    pub peg_range_m: Option<f32>,
    #[serde(default)]
    pub steal_window_secs: Option<f32>,
    /// Scales the exit speed of every contact grade (`exit_solid`,
    /// `exit_perfect`): a yard plays a softer ball off a lighter bat, so
    /// its houses are a poke, not a routine fly, away.
    #[serde(default)]
    pub exit_scale: Option<f32>,
    /// Glove-to-release time of every throw (`PaceTuning::throw_transfer_secs`):
    /// a peg is a snap toss, not a crow-hop.
    #[serde(default)]
    pub throw_transfer_secs: Option<f32>,
}

/// A park defined in a `.ron` file (`src/game/core/parks/`): its menu name,
/// its rule changes, and its whole [`FieldSpec`](crate::game::variant::FieldSpec)
/// — geometry, players, cameras, props, zones and road. A new park is a new
/// file plus one line in [`PARK_FILES`]; no other code.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParkFile {
    pub name: String,
    #[serde(default)]
    pub rules: RuleOverrides,
    pub field: crate::game::variant::FieldSpec,
}

/// The park files built into the game, in menu order after the stadium.
/// The first is the front yard ([`crate::game::variant::VariantId::FrontYard`]).
pub const PARK_FILES: &[(&str, &str)] = &[("front_yard.ron", include_str!("parks/front_yard.ron"))];

/// Parses one park file's text, adding each prop's zone to the field's own.
pub fn parse_park(text: &str) -> Result<ParkFile, String> {
    let mut park: ParkFile = ron::from_str(text).map_err(|e| e.to_string())?;
    let from_props: Vec<Zone> = park.field.props.iter().filter_map(Prop::zone).collect();
    park.field.zones.extend(from_props);
    Ok(park)
}

/// Every built-in park, parsed once. A broken built-in file is a build bug
/// (a unit test parses each), so it panics with the file's name.
pub fn parks() -> &'static [ParkFile] {
    static PARKS: OnceLock<Vec<ParkFile>> = OnceLock::new();
    PARKS.get_or_init(|| {
        PARK_FILES
            .iter()
            .map(|(name, text)| {
                parse_park(text).unwrap_or_else(|e| panic!("park file {name}: {e}"))
            })
            .collect()
    })
}

/// Fielders can't plan a route onto a zone that starts below this height (a
/// house, a hedge, a fence); one that starts higher (a roof) is overhead.
pub const FIELDER_REACH_Y: f32 = 2.0;

impl Zone {
    /// Whether a fielder is barred from standing in this zone's footprint.
    pub fn bars_fielders(&self) -> bool {
        self.fielders_out || (self.solid && self.y_min < FIELDER_REACH_Y)
    }
}

/// `target` moved out of every zone that bars fielders
/// ([`Zone::bars_fielders`]): onto the nearest point of the zone's edge, then
/// `margin` metres outside it. Targets already clear come back unchanged, so
/// a park without such zones never moves anyone.
pub fn keep_fielder_out(zones: &[Zone], target: Vec3, margin: f32) -> Vec3 {
    let mut p = Vec2::new(target.x, target.z);
    // A push out of one zone can land in a neighbour; a few passes settle it.
    for _ in 0..4 {
        let Some(zone) = zones
            .iter()
            .find(|z| z.bars_fielders() && in_polygon(p, &z.footprint))
        else {
            break;
        };
        p = push_outside(p, &zone.footprint, margin);
    }
    Vec3::new(p.x, target.y, p.y)
}

/// The nearest point of `poly`'s boundary to `p`, stepped `margin` outward.
fn push_outside(p: Vec2, poly: &[Vec2], margin: f32) -> Vec2 {
    let n = poly.len();
    let mut best = (f32::INFINITY, p, Vec2::ZERO);
    for i in 0..n {
        let a = poly[i];
        let e = poly[(i + 1) % n] - a;
        let t = ((p - a).dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
        let q = a + e * t;
        let d = p.distance(q);
        if d < best.0 {
            best = (d, q, e);
        }
    }
    let (_, q, e) = best;
    // Step off the edge along its normal, on whichever side is outside.
    let normal = Vec2::new(e.y, -e.x).normalize_or_zero();
    let out = q + normal * margin;
    if in_polygon(out, poly) {
        q - normal * margin
    } else {
        out
    }
}

/// The first zone the segment `a → b` touches, as `(zone index, fraction)`.
/// Plain areas (not solid, nothing called: the yard the runners circle) are
/// not in a flight's way and are skipped.
pub fn first_entry(zones: &[Zone], a: Vec3, b: Vec3) -> Option<(usize, f32)> {
    zones
        .iter()
        .enumerate()
        .filter(|(_, z)| z.solid || z.outcome != ZoneOutcome::InPlay)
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
