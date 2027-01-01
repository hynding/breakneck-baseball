//! Fair/foul geometry, fielder catch-time reads, the outfield fence, and
//! numeric flight prediction for a batted ball.

use bevy::math::{Vec2, Vec3};
use bevy::prelude::Resource;

use crate::game::park::{Zone, ZoneHit, first_entry};
use crate::game::variant::{FieldSpec, PaceTuning};

use super::{CONTACT_HEIGHT, GRAVITY};

/// Is a ground position in fair territory (the wedge opening toward +Z)?
pub fn is_fair(pos: Vec3, field: &FieldSpec) -> bool {
    pos.z > 1.0 && pos.x.abs() <= pos.z * field.fair_half_angle.tan() + 0.01
}

/// Radial fence distance in the direction of `pos`, interpolated from the
/// foul lines to straightaway centre. The single source of truth for where
/// the wall stands: home-run classification, the spawned wall geometry, and
/// the fielders' don't-run-through-the-wall caps all read it.
pub fn fence_at(pos: Vec3, field: &FieldSpec) -> f32 {
    let dist = Vec2::new(pos.x, pos.z).length();
    let cos_half = field.fair_half_angle.cos();
    let centeredness = (((pos.z / dist.max(0.001)) - cos_half) / (1.0 - cos_half)).clamp(0.0, 1.0);
    field.fence_line + (field.fence_center - field.fence_line) * centeredness
}

// ── Wind ──────────────────────────────────────────────────────────────────────

/// The wind over the field this game: world metres per second, horizontal
/// (+Z blows out to centre, +X toward left field). Zero is a calm day.
/// Drawn at game start by `flow`; every flight — the live ball and every
/// prediction of it — reads the same value, so the fielders, the camera
/// and the home-run call all see the ball the wind actually carries.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct Wind(pub Vec3);

/// The air's grip on a ball in a moving air mass. The game's own drag
/// ([`crate::game::ball::BALL_DRAG_FACTOR`]) is tuned far below real air
/// for the arcade flight, so the wind gets its own coupling, sized to the
/// real rule of thumb: about 3 ft of carry per mph of tail wind on a
/// 400 ft fly, and a bit less taken off by the same wind blowing in (per
/// docs/BASEBALL.md, "Wind").
pub const WIND_DRAG: f32 = 0.004;

/// The extra acceleration the wind puts on a ball moving at `vel`: the
/// change in drag from moving through moving air, to first order in the
/// wind — `k·(|v|·w + (v̂·w)·v)`. A tail wind pushes the ball along, a head
/// wind holds it up, a cross wind drifts it sideways.
pub fn wind_accel(vel: Vec3, wind: Vec3) -> Vec3 {
    let speed = vel.length();
    if speed < 1e-3 || wind == Vec3::ZERO {
        return Vec3::ZERO;
    }
    WIND_DRAG * (speed * wind + (vel.dot(wind) / speed) * vel)
}

/// Metres per second in a mile per hour.
pub const MPS_PER_MPH: f32 = 0.44704;

/// How the broadcast reads a wind: speed in whole mph and where it blows,
/// from the plate's point of view ("OUT TO LF", "IN FROM CF", "L TO R").
/// Under 2 mph is calm.
pub fn wind_report(wind: Vec3) -> String {
    let mph = (Vec2::new(wind.x, wind.z).length() / MPS_PER_MPH).round() as u32;
    if mph < 2 {
        return "WIND CALM".to_string();
    }
    // Compass from the plate: 0° = out to centre (+Z), 90° = toward left
    // field (+X, screen left), in 45° sectors.
    let deg = wind.x.atan2(wind.z).to_degrees();
    let sector = ((deg + 360.0 + 22.5) / 45.0) as usize % 8;
    let dir = [
        "OUT TO CF",
        "OUT TO LF",
        "R TO L",
        "IN FROM RF",
        "IN FROM CF",
        "IN FROM LF",
        "L TO R",
        "OUT TO RF",
    ][sector];
    format!("WIND {mph} {dir}")
}

/// Time for a fielder at `from` to reach `landing`, first step included.
pub fn catch_time(from: Vec3, landing: Vec3, pace: &PaceTuning) -> f32 {
    pace.reaction_secs
        + Vec2::new(landing.x - from.x, landing.z - from.z).length() / pace.fielder_speed
}

/// The fielder (index into `fielders`) best placed to catch a ball landing at
/// `landing` after `hang` seconds — `None` if nobody can make it.
pub fn best_catcher(
    fielders: &[Vec3],
    landing: Vec3,
    hang: f32,
    pace: &PaceTuning,
) -> Option<usize> {
    fielders
        .iter()
        .enumerate()
        .map(|(i, f)| (i, catch_time(*f, landing, pace)))
        .filter(|(_, t)| *t <= hang)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Fraction of the horizontal launch speed a ground ball keeps once it is
/// down and skipping (the first bounces eat the rest), and the per-second
/// decay of that speed as it rolls — the analytic twin of the live ball's
/// restitution + rolling resistance (`ball::apply_drag`). Calibrated against
/// the 2026-10 realism harness: too fast and infielders give up on balls
/// they would field; too slow and they wait at a spot the ball never reaches.
const GROUND_SPEED_RETAIN: f32 = 0.6;
const GROUND_SPEED_DECAY: f32 = 0.9;
/// A fielder may arrive this much after the ball and still cut it off — he
/// is ranging to a spot on its path, not diving at a point in time.
const GROUND_WAIT_MARGIN: f32 = 0.35;
/// How far ahead the roll is projected when looking for a cut-off.
const GROUND_HORIZON_SECS: f32 = 6.0;

/// Where the infield cuts off a ground ball: a point on the ball's roll path
/// (straight on from its first bounce `landing`, along the `launch`
/// direction, slowing as it goes) that some fielder reaches no later than
/// the ball, chosen as early on the path as possible so the throw is short.
/// Returns that fielder (index into `fielders`) and the spot; `None` with
/// the roll's end when nobody can cut it off and the ball will be run down.
///
/// Before this, a grounder's chaser was whoever could reach its *first
/// bounce* soonest — three metres in front of the plate, i.e. the catcher
/// or pitcher — and every other infielder went to cover a bag, so a 60 mph
/// grounder skipped untouched through the infield for a double.
pub fn ground_intercept(
    fielders: &[Vec3],
    landing: Vec3,
    launch: Vec3,
    pace: &PaceTuning,
) -> (Option<usize>, Vec3) {
    let hvel = Vec2::new(launch.x, launch.z) * GROUND_SPEED_RETAIN;
    roll_intercept(fielders, landing, hvel, pace)
}

/// [`ground_intercept`] for a ball already on the ground: the chaser
/// re-plans every frame from the live position and horizontal velocity, so
/// a hot grounder is met on its path rather than chased from behind (a
/// 40 m/s grounder outruns a 7 m/s fielder until it has rolled past the
/// outfield grass — the 2026-10 harness measured a .60 BABIP on grounders
/// off the chase-the-ball targeting). Returns the cut-off spot, or `None`
/// when this fielder cannot get in front of it before it stops.
pub fn ground_intercept_from(
    fielder: Vec3,
    pos: Vec3,
    vel: Vec3,
    pace: &PaceTuning,
) -> Option<Vec3> {
    let hvel = Vec2::new(vel.x, vel.z);
    let (who, spot) = roll_intercept(&[fielder], pos, hvel, pace);
    who.map(|_| spot)
}

/// How soon a fielder at `fielder` can have his glove on a ball rolling
/// from `pos` with velocity `vel`: the first moment on its roll path he can
/// be standing there (by [`catch_time`]), or, when it gets by him for good,
/// the time to run it down where it stops. What decides who takes a ball
/// on the ground once it is rolling (`fielding::chase_and_gather`'s
/// hand-off).
pub fn ground_reach_secs(fielder: Vec3, pos: Vec3, vel: Vec3, pace: &PaceTuning) -> f32 {
    let hvel = Vec2::new(vel.x, vel.z);
    let dir = hvel.normalize_or_zero();
    let v0 = hvel.length();
    let point = |t: f32| {
        let s = v0 * (1.0 - (-GROUND_SPEED_DECAY * t).exp()) / GROUND_SPEED_DECAY;
        Vec3::new(pos.x + dir.x * s, 0.0, pos.z + dir.y * s)
    };
    let mut t = 0.0;
    while t <= GROUND_HORIZON_SECS {
        if catch_time(fielder, point(t), pace) <= t {
            return t;
        }
        t += 0.1;
    }
    catch_time(fielder, point(GROUND_HORIZON_SECS), pace).max(GROUND_HORIZON_SECS)
}

fn roll_intercept(
    fielders: &[Vec3],
    start: Vec3,
    hvel: Vec2,
    pace: &PaceTuning,
) -> (Option<usize>, Vec3) {
    let dir = hvel.normalize_or_zero();
    let v0 = hvel.length();
    let along = |t: f32| v0 * (1.0 - (-GROUND_SPEED_DECAY * t).exp()) / GROUND_SPEED_DECAY;
    let point = |t: f32| {
        let s = along(t);
        Vec3::new(start.x + dir.x * s, 0.0, start.z + dir.y * s)
    };
    let mut t = 0.0;
    while t <= GROUND_HORIZON_SECS {
        let p = point(t);
        if let Some((i, _)) = fielders
            .iter()
            .enumerate()
            .map(|(i, f)| (i, catch_time(*f, p, pace)))
            .filter(|(_, ft)| *ft <= t + GROUND_WAIT_MARGIN)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            return (Some(i), p);
        }
        t += 0.1;
    }
    (None, point(GROUND_HORIZON_SECS))
}

/// Angular damping on the live ball (`ball::spawn_ball`'s `Damping`): how
/// fast its spin, and so its Magnus bend, bleeds off in flight. Shared so
/// the prediction and the ball can't drift apart.
pub const SPIN_DAMPING: f32 = 0.1;

/// The flight model's fixed step. The live ball flies on this clock too
/// (`ball::fly_on_clock`), so a pitch or a fly follows the same path at any
/// frame rate and comes down exactly where [`trace_flight`] said it would.
pub const FLIGHT_STEP_SECS: f32 = 1.0 / 120.0;

/// A ball in free flight: where it is, how fast it moves, how it spins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    pub pos: Vec3,
    pub vel: Vec3,
    pub spin: Vec3,
}

/// Advances a free flight by one [`FLIGHT_STEP_SECS`]: drag, Magnus, spin
/// decay, wind, gravity, then the move. The one integrator both the
/// predictions and the live ball use. Pass `Vec3::ZERO` wind for a pitch
/// (only a batted ball feels it, `ball::Batted`).
pub fn flight_step(
    s: FlightState,
    drag_factor: f32,
    magnus_factor: f32,
    wind: Vec3,
) -> FlightState {
    let dt = FLIGHT_STEP_SECS;
    let mut v = s.vel;
    let speed = v.length();
    v += -drag_factor * speed * v * dt;
    v += magnus_factor * s.spin.cross(v) * dt;
    // The spin bleeds off the way Rapier's angular damping takes it
    // (`ω /= 1 + dt·d` per step); without it a deep fly's Magnus carry was
    // over-predicted by ~2 m at 100 mph.
    let spin = s.spin / (1.0 + dt * SPIN_DAMPING);
    v += wind_accel(v, wind) * dt;
    v.y -= GRAVITY * dt;
    FlightState {
        pos: s.pos + v * dt,
        vel: v,
        spin,
    }
}

/// Numerically integrates a batted ball's flight from contact height with the
/// same gravity + drag + Magnus + wind model the live ball uses
/// (`ball::apply_drag`, `ball::apply_magnus`, [`wind_accel`], spin decaying
/// at [`SPIN_DAMPING`]), returning the landing point (y = 0) and hang time.
/// This is what fielder choreography chases — the *visual* ball's touchdown,
/// not the balance-tuned range in [`classify_batted_ball`].
pub fn predict_landing(
    vel: Vec3,
    spin: Vec3,
    drag_factor: f32,
    magnus_factor: f32,
    wind: Vec3,
) -> (Vec3, f32) {
    predict_landing_from(
        Vec3::new(0.0, CONTACT_HEIGHT, 0.0),
        vel,
        spin,
        drag_factor,
        magnus_factor,
        wind,
    )
}

/// [`predict_landing`] from an arbitrary mid-flight state — what a chasing
/// fielder re-plans against every frame as the live ball bends. Ignores park
/// zones; [`trace_flight`] is the zone-aware form.
pub fn predict_landing_from(
    start: Vec3,
    vel: Vec3,
    spin: Vec3,
    drag_factor: f32,
    magnus_factor: f32,
    wind: Vec3,
) -> (Vec3, f32) {
    let trace = trace_flight(start, vel, spin, drag_factor, magnus_factor, wind, &[]);
    (trace.landing, trace.hang_time)
}

/// [`trace_flight`] from contact — the call [`predict_landing`] makes, with
/// the park's zones in the way.
pub fn predict_flight(
    vel: Vec3,
    spin: Vec3,
    drag_factor: f32,
    magnus_factor: f32,
    wind: Vec3,
    zones: &[Zone],
) -> FlightTrace {
    trace_flight(
        Vec3::new(0.0, CONTACT_HEIGHT, 0.0),
        vel,
        spin,
        drag_factor,
        magnus_factor,
        wind,
        zones,
    )
}

/// A predicted flight traced through the park's zones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightTrace {
    /// Where the ball comes down (y = 0) — or, when it first runs into a
    /// solid zone, the ground point under that touch: the ball caroms off
    /// there, so that is where a fielder should go.
    pub landing: Vec3,
    /// Seconds until that landing (or touch).
    pub hang_time: f32,
    /// The first zone touched on the fly, if any.
    pub hit: Option<ZoneHit>,
}

/// Integrates the flight exactly as [`predict_landing_from`] does, testing
/// each step's segment against `zones` ([`crate::game::park::first_entry`]):
/// the trace stops at the first zone touched on the fly. A non-solid zone
/// (an area such as a backyard) is reported at its entry but the ball flies
/// on to its landing; a solid one (a house) ends the flight at the touch.
/// With no zones this is the classic landing prediction, bit for bit.
pub fn trace_flight(
    start: Vec3,
    vel: Vec3,
    spin: Vec3,
    drag_factor: f32,
    magnus_factor: f32,
    wind: Vec3,
    zones: &[Zone],
) -> FlightTrace {
    let mut state = FlightState {
        pos: start,
        vel,
        spin,
    };
    let dt = FLIGHT_STEP_SECS;
    let mut t = 0.0;
    let mut hit: Option<ZoneHit> = None;
    while state.pos.y > 0.0 && t < 15.0 {
        let pos = state.pos;
        state = flight_step(state, drag_factor, magnus_factor, wind);
        let next = state.pos;
        if hit.is_none()
            && let Some((zone, f)) = first_entry(zones, pos, next)
        {
            let at = pos + (next - pos) * f;
            let time = t + dt * f;
            hit = Some(ZoneHit {
                zone,
                pos: at,
                time,
            });
            if zones[zone].solid {
                return FlightTrace {
                    landing: Vec3::new(at.x, 0.0, at.z),
                    hang_time: time,
                    hit,
                };
            }
        }
        t += dt;
    }
    let pos = state.pos;
    FlightTrace {
        landing: Vec3::new(pos.x, 0.0, pos.z),
        hang_time: t,
        hit,
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "predict.test.rs"]
mod tests;
