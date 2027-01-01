//! Baseball physics — the ball entity and all systems that act on it.
//!
//! The ball is a dynamic Rapier rigid body with realistic restitution and
//! friction coefficients. A pitch or a batted ball in free flight flies on
//! the flight model's own fixed clock ([`fly_on_clock`], the same
//! `rules::flight_step` every prediction integrates), so it takes the same
//! path at any frame rate; Rapier takes the ball back at its first touch.
//! Everything else in the air (throws, bounces, rolls) gets aerodynamic drag
//! and Magnus lift once per frame (Rapier integrates the whole frame in
//! substeps; see `physics_clock`).
//!
//! **Key constants** (official MLB baseball):
//! - Diameter: 2.9 – 3.0 in  ≈ **0.074 m** (radius ≈ 0.037 m)
//! - Mass: 5 – 5.25 oz       ≈ **0.148 kg**
//! - Coefficient of restitution: ≈ **0.55**

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::game::theme::Theme;
use crate::game::variant::FieldSpec;
use crate::game::{GameState, GameplayEntity};

/// Official ball radius in metres — canonically defined in `core::rules` as
/// `BALL_RADIUS_M` (the pure rules module needs it too); re-exported here
/// under its original name so every existing `ball::BALL_RADIUS` path still
/// resolves unchanged.
pub use crate::game::rules::BALL_RADIUS_M as BALL_RADIUS;
/// Official ball mass in kilograms.
pub const BALL_MASS: f32 = 0.148;
/// Aerodynamic drag coefficient × reference area (simplified).
pub const BALL_DRAG_FACTOR: f32 = 0.0003;
/// Magnus coefficient: acceleration = `MAGNUS_FACTOR · (ω × v)`. Tuned so a
/// max-backspin fastball rises ~0.25 m over its flight — readable, not silly.
pub const MAGNUS_FACTOR: f32 = 0.0028;

/// Collision group for the ball; [`PLAYER_GROUP`] capsules are excluded from
/// its filter. Outcomes are analytic, so a ball–player contact adds nothing —
/// and a pitched ball glancing off the batter's collider would turn a strike
/// into a wild deflection.
pub const BALL_GROUP: Group = Group::GROUP_1;
/// Collision group for player capsules.
pub const PLAYER_GROUP: Group = Group::GROUP_2;

// ── Marker components ─────────────────────────────────────────────────────────
/// Marks the active baseball in play.
#[derive(Component)]
pub struct Baseball;

/// Indicates the ball is currently in flight (has been pitched or batted).
#[derive(Component)]
pub struct InFlight;

/// The ball has been hit (set on contact, cleared by the next pitch): only
/// a batted ball feels the wind. A real crosswind moves a pitch by about
/// an inch, but the game's wind coupling is sized for a 4-second fly, and
/// on a pitch it drifted enough to plunk batters.
#[derive(Component)]
pub struct Batted;

/// Same, mutable, plus whether it was hit ([`Batted`]) — used by the
/// per-tick aerodynamics systems.
type FlyingBallMut<'w, 's> =
    Query<'w, 's, (&'static Transform, &'static mut Velocity, Has<Batted>), FreeBall>;

/// A ball in the air that isn't on the flight clock ([`Aloft`]): a throw,
/// a bounce, a roll — the per-frame aerodynamics act on it.
type FreeBall = (With<Baseball>, With<InFlight>, Without<Aloft>);

/// A pitch or batted ball on the flight clock ([`fly_on_clock`]): the two
/// fixed flight steps around the ball's present moment, and what the ball's
/// pose should read after this frame's physics step. Anything else that
/// moves the ball (a catch, a carry, a carom, a reset) shows up as a pose
/// that doesn't match, and the ball goes back to plain physics.
#[derive(Component, Clone, Copy, Debug)]
pub struct Aloft {
    prev: crate::game::rules::FlightState,
    next: crate::game::rules::FlightState,
    /// Seconds `next` is ahead of the ball's present moment, in `[0, step)`.
    ahead: f32,
    /// The pose (position, velocity) set for the end of the last frame.
    expect: Option<(Vec3, Vec3)>,
}

impl Aloft {
    /// A flight starting from `pos` at `vel` with `spin`.
    pub fn launch(pos: Vec3, vel: Vec3, spin: Vec3) -> Self {
        let state = crate::game::rules::FlightState { pos, vel, spin };
        Self {
            prev: state,
            next: state,
            ahead: 0.0,
            expect: None,
        }
    }
}

/// The ball on the flight clock, with what [`fly_on_clock`] sets on it.
type AloftBalls<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Transform,
        &'static mut Velocity,
        &'static mut GravityScale,
        &'static mut Aloft,
        Has<Batted>,
        Has<InFlight>,
    ),
    With<Baseball>,
>;

/// Below this height the flight clock hands the ball back to physics: the
/// ground is near, and bounces and rolls are Rapier's.
const ALOFT_FLOOR: f32 = BALL_RADIUS * 3.0;

/// How far the ball's pose may drift from what the flight clock set before
/// it counts as moved by something else (Rapier's float round-off is far
/// below this).
const ALOFT_SLACK: f32 = 1e-3;

// ── Events ────────────────────────────────────────────────────────────────────
/// Fired when a pitch is thrown. Carries the initial world-space velocity and
/// the spin that will Magnus-bend the flight.
#[derive(Message)]
pub struct PitchEvent {
    /// Velocity vector in world space (m/s).
    pub velocity: Vec3,
    /// Angular velocity in world space (rad/s).
    pub spin: Vec3,
}

/// Fired when the ball is hit by the batter.
#[derive(Message)]
pub struct HitEvent {
    /// Velocity imparted to the ball (m/s).
    pub velocity: Vec3,
}

/// Fired when a live ball caroms off the outfield wall — consumed by flow
/// (the "OFF THE WALL!" call), the camera (impact kick), and fx (sparks).
#[derive(Message, Clone, Copy)]
pub struct WallBangEvent {
    pub pos: Vec3,
}

/// Minimum impact speed (m/s) for a carom to register as a wall bang.
const WALL_BANG_MIN_SPEED: f32 = 8.0;

/// Reports ball ↔ outfield-wall contacts as [`WallBangEvent`]s.
fn detect_wall_bang(
    mut collisions: MessageReader<CollisionEvent>,
    ball_q: Query<(Entity, &Transform, &Velocity), With<Baseball>>,
    walls: Query<(), With<crate::game::field::OutfieldWall>>,
    mut bangs: MessageWriter<WallBangEvent>,
) {
    let Ok((ball_entity, ball_tf, vel)) = ball_q.single() else {
        return;
    };
    for event in collisions.read() {
        let CollisionEvent::Started(a, b, _) = event else {
            continue;
        };
        let other = if *a == ball_entity {
            *b
        } else if *b == ball_entity {
            *a
        } else {
            continue;
        };
        if walls.get(other).is_ok() && vel.linvel.length() >= WALL_BANG_MIN_SPEED {
            bangs.write(WallBangEvent {
                pos: ball_tf.translation,
            });
        }
    }
}

// ── Plugin ────────────────────────────────────────────────────────────────────

pub struct BallPlugin;

impl Plugin for BallPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<crate::game::rules::Wind>()
            .add_message::<PitchEvent>()
            .add_message::<HitEvent>()
            .add_message::<WallBangEvent>()
            .add_systems(crate::game::game_start(), spawn_ball)
            .add_systems(
                Update,
                // Chained: these all touch the one ball's velocity/state, so
                // an unpinned order would make its flight depend on the
                // schedule's ambiguity tie-breaks (see `GameplayOrder`). The
                // order is the physical pipeline: launch events first, then
                // the per-frame aerodynamic corrections, then the wall/bounds
                // reactions. (The flight ghosts are cosmetic: `fx::ball_read`.)
                (
                    apply_pitch,
                    apply_hit,
                    fly_on_clock,
                    apply_drag,
                    apply_magnus,
                    detect_wall_bang,
                    reset_ball_if_out_of_bounds,
                )
                    .chain()
                    .in_set(crate::game::GameplayOrder::Ball)
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

// ── Startup: spawn the ball at rest on the pitcher's mound ───────────────────
fn spawn_ball(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    field: Res<FieldSpec>,
    theme: Res<Theme>,
) {
    // The rendered ball is deliberately larger than the physics ball (a real
    // baseball is a 7 cm dot at broadcast distance) and self-lit so it reads
    // against grass, sky, and asphalt alike. Collider stays regulation.
    let visual_radius = BALL_RADIUS * theme.ball.visual_scale;

    commands.spawn((
        Baseball,
        GameplayEntity,
        // The render parts. `fx::ball_read` draws a blob shadow straight
        // under the flying ball at every tier; a map shadow as well would
        // double it on Medium/High.
        (
            Mesh3d(meshes.add(Sphere::new(visual_radius))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: theme.ball.color,
                emissive: theme.ball.emissive,
                perceptual_roughness: 0.4,
                ..default()
            })),
            bevy::light::NotShadowCaster,
        ),
        Transform::from_xyz(0.0, BALL_RADIUS + 0.25, field.pitch_distance),
        RigidBody::Dynamic,
        Collider::ball(BALL_RADIUS),
        Velocity::zero(),
        GravityScale(1.0),
        // Accurate coefficient of restitution for a baseball.
        Restitution {
            coefficient: 0.55,
            combine_rule: CoefficientCombineRule::Min,
        },
        Friction {
            coefficient: 0.5,
            combine_rule: CoefficientCombineRule::Average,
        },
        ColliderMassProperties::Mass(BALL_MASS),
        // Continuous collision detection prevents tunnelling at high speeds.
        Ccd::enabled(),
        // Allow rotation (spin) but dampen it slightly.
        Damping {
            linear_damping: 0.0,
            angular_damping: crate::game::rules::SPIN_DAMPING,
        },
        CollisionGroups::new(BALL_GROUP, !PLAYER_GROUP),
        ActiveEvents::COLLISION_EVENTS,
    ));
}

// ── Systems ───────────────────────────────────────────────────────────────────

/// Responds to a [`PitchEvent`] by giving the ball the specified velocity and
/// marking it as in-flight.
fn apply_pitch(
    mut events: MessageReader<PitchEvent>,
    mut query: Query<(Entity, &mut Velocity, &mut Transform), With<Baseball>>,
    field: Res<FieldSpec>,
    mut commands: Commands,
) {
    for event in events.read() {
        for (entity, mut vel, mut tf) in &mut query {
            // The release is solved from the rubber's reset spot; a park
            // without a mound (the yard's sidewalk) lets the waiting ball
            // drop to the ground, so put it back in the hand first. On a
            // mound it is already there and is left untouched.
            let release = crate::game::rules::mound_reset_pos(field.pitch_distance);
            if tf.translation.distance(release) > 0.05 {
                tf.translation = release;
            }
            vel.linvel = event.velocity;
            vel.angvel = event.spin;
            commands
                .entity(entity)
                .insert((
                    InFlight,
                    Aloft::launch(tf.translation, event.velocity, event.spin),
                ))
                .remove::<Batted>();
        }
    }
}

/// Responds to a [`HitEvent`] by setting the ball's velocity and keeping the
/// in-flight marker active.
fn apply_hit(
    mut events: MessageReader<HitEvent>,
    mut query: Query<(Entity, &mut Velocity, &Transform), With<Baseball>>,
    mut commands: Commands,
) {
    for event in events.read() {
        for (entity, mut vel, tf) in &mut query {
            vel.linvel = event.velocity;
            vel.angvel = crate::game::rules::hit_spin(event.velocity);
            commands.entity(entity).insert((
                InFlight,
                Batted,
                Aloft::launch(tf.translation, vel.linvel, vel.angvel),
            ));
        }
    }
}

/// Flies a pitch or batted ball on the flight model's fixed clock.
///
/// The flight is advanced in whole [`crate::game::rules::FLIGHT_STEP_SECS`]
/// steps of [`crate::game::rules::flight_step`] — the integrator every
/// landing prediction runs — and the ball is placed on that path at this
/// frame's end: its velocity is the path's, gravity is off, and its start
/// is nudged (by about a millimetre) so Rapier's step of `velocity × dt`
/// lands it exactly there. Rapier still sweeps it, so walls and houses
/// still stop it. The frame rate only picks which moments of the one
/// flight are drawn.
///
/// The ball goes back to plain physics (gravity on, [`apply_drag`] and
/// [`apply_magnus`] per frame) when it nears the ground, when it leaves
/// flight, or when its pose isn't the one set last frame — a carom, a
/// catch, a carry or a reset moved it.
fn fly_on_clock(
    mut balls: AloftBalls,
    time: Res<Time>,
    wind: Res<crate::game::rules::Wind>,
    mut commands: Commands,
) {
    use crate::game::rules::{FLIGHT_STEP_SECS, flight_step};
    let dt = time.delta_secs();
    for (entity, mut tf, mut vel, mut gravity, mut aloft, batted, flying) in &mut balls {
        let moved = aloft.expect.is_some_and(|(pos, v)| {
            tf.translation.distance(pos) > ALOFT_SLACK || vel.linvel.distance(v) > ALOFT_SLACK
        });
        if !flying || moved {
            gravity.0 = 1.0;
            commands.entity(entity).remove::<Aloft>();
            continue;
        }
        let wind = if batted { wind.0 } else { Vec3::ZERO };
        aloft.ahead -= dt;
        while aloft.ahead < 0.0 {
            aloft.prev = aloft.next;
            aloft.next = flight_step(aloft.next, BALL_DRAG_FACTOR, MAGNUS_FACTOR, wind);
            aloft.ahead += FLIGHT_STEP_SECS;
        }
        let f = 1.0 - aloft.ahead / FLIGHT_STEP_SECS;
        let pos = aloft.prev.pos.lerp(aloft.next.pos, f);
        if pos.y < ALOFT_FLOOR {
            // Let physics bring it down from here, at its true speed.
            gravity.0 = 1.0;
            commands.entity(entity).remove::<Aloft>();
            continue;
        }
        let v = aloft.prev.vel.lerp(aloft.next.vel, f);
        tf.translation = pos - v * dt;
        vel.linvel = v;
        vel.angvel = aloft.prev.spin.lerp(aloft.next.spin, f);
        gravity.0 = 0.0;
        aloft.expect = Some((pos, v));
    }
}

/// Applies a simplified quadratic aerodynamic drag every physics frame.
///
/// `F_drag = -drag_factor × |v|² × v̂`
///
/// Airborne after contact, the wind adds its own push ([`crate::game::rules::wind_accel`],
/// the same term every landing prediction integrates); a ball on the grass
/// is left to the rolling resistance below.
fn apply_drag(mut query: FlyingBallMut, time: Res<Time>, wind: Res<crate::game::rules::Wind>) {
    let dt = time.delta_secs();
    for (transform, mut vel, batted) in &mut query {
        let speed = vel.linvel.length();
        if speed > 0.0 {
            let drag = -BALL_DRAG_FACTOR * speed * speed * vel.linvel / speed;
            vel.linvel += drag * dt;
        }
        if batted && transform.translation.y > BALL_RADIUS * 3.0 {
            let push = crate::game::rules::wind_accel(vel.linvel, wind.0);
            vel.linvel += push * dt;
        }
        // Rolling resistance: once the ball is down and barely bouncing,
        // bleed horizontal speed so grounders die instead of rolling forever.
        if transform.translation.y < BALL_RADIUS * 3.0 && vel.linvel.y.abs() < 1.0 {
            let f = (-1.6 * dt).exp();
            vel.linvel.x *= f;
            vel.linvel.z *= f;
        }
    }
}

/// Magnus effect: spin bends flight. Backspin rides, topspin dives, sidespin
/// tails — this is what makes a curveball a curveball.
fn apply_magnus(mut query: Query<&mut Velocity, FreeBall>, time: Res<Time>) {
    let dt = time.delta_secs();
    for mut vel in &mut query {
        let angvel = vel.angvel;
        let lift = MAGNUS_FACTOR * angvel.cross(vel.linvel);
        vel.linvel += lift * dt;
    }
}

/// Resets the ball to the pitcher's mound if it falls below the world or flies
/// beyond the field's playable radius. A ball that was still in flight gets a
/// synthetic [`LiveBallEvent::Landed`] at its pre-reset position first: the
/// teleport used to swallow the landing entirely, leaving a foul into the
/// stands to dead-air until the live-play clock expired — up to 11 s of a
/// motionless ball with no call (TODO 92).
fn reset_ball_if_out_of_bounds(
    mut query: Query<(&mut Transform, &mut Velocity), With<Baseball>>,
    mut commands: Commands,
    entity_query: Query<Entity, (With<Baseball>, With<InFlight>)>,
    field: Res<FieldSpec>,
    mut landed: MessageWriter<crate::game::flow::LiveBallEvent>,
) {
    for (mut transform, mut vel) in &mut query {
        let pos = transform.translation;
        let out = pos.y < -10.0 || Vec2::new(pos.x, pos.z).length() > field.bounds;
        if out {
            // Foul territory only: a *fair* ball out here is a home run,
            // already classified at contact — a synthetic Landed would
            // second-guess that call.
            if !entity_query.is_empty() && !crate::game::rules::is_fair(pos, &field) {
                landed.write(crate::game::flow::LiveBallEvent::Landed { pos });
            }
            transform.translation = Vec3::new(0.0, BALL_RADIUS + 0.25, field.pitch_distance);
            vel.linvel = Vec3::ZERO;
            vel.angvel = Vec3::ZERO;

            for entity in &entity_query {
                commands.entity(entity).remove::<InFlight>();
            }
        }
    }
}

#[cfg(test)]
#[path = "ball.test.rs"]
mod tests;
