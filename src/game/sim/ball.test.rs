//! Unit tests for [`super`] — ball flight.

use super::*;
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

/// Launches the flight tests fly: a deep fly to centre (~100 mph at 28°)
/// and a game-typical Perfect drive into the gap (~85 mph at 20°, pulled).
const LAUNCHES: [(f32, f32, f32); 2] = [(44.7, 28.0, 0.0), (38.0, 20.0, -18.0)];

/// A batted ball from the plate at bat height: `speed` m/s, `launch`°
/// up, `yaw`° off dead centre, with `rules::hit_spin`'s spin.
fn batted(speed: f32, launch: f32, yaw: f32) -> (Vec3, Vec3, Vec3) {
    let (l, y) = (launch.to_radians(), yaw.to_radians());
    let launch = Vec3::new(l.cos() * y.sin(), l.sin(), l.cos() * y.cos()) * speed;
    (
        Vec3::new(0.0, 1.0, 0.5),
        launch,
        crate::game::rules::hit_spin(launch),
    )
}

/// Flies the ball with only physics and the flight systems running,
/// stepped at `fps`, and returns where and when it first passes `done`
/// (linearly interpolated within the frame by `depth`, which goes from
/// positive to zero or below at the crossing).
fn fly_at(
    fps: f64,
    (start, vel, spin): (Vec3, Vec3, Vec3),
    batted_ball: bool,
    depth: impl Fn(Vec3) -> f32,
) -> (Vec3, f32) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        bevy::asset::AssetPlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::scene::ScenePlugin,
        RapierPhysicsPlugin::<NoUserData>::default(),
        crate::game::physics_clock::PhysicsClockPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / fps,
    )))
    .init_resource::<crate::game::rules::Wind>();
    // Only the flight systems from `BallPlugin`'s chain act on a ball in
    // free flight (launch, wall and bounds systems never fire here).
    app.add_systems(Update, (fly_on_clock, apply_drag, apply_magnus).chain());

    let mut ball = app.world_mut().spawn((
        Baseball,
        InFlight,
        Aloft::launch(start, vel, spin),
        Transform::from_translation(start),
        RigidBody::Dynamic,
        Collider::ball(BALL_RADIUS),
        ColliderMassProperties::Mass(BALL_MASS),
        GravityScale(1.0),
        Velocity {
            linvel: vel,
            angvel: spin,
        },
        Damping {
            linear_damping: 0.0,
            angular_damping: crate::game::rules::SPIN_DAMPING,
        },
    ));
    if batted_ball {
        ball.insert(Batted);
    }
    let ball = ball.id();

    // `t` counts from the first update; a zero-delta first frame is common
    // to every frame rate, so it cancels in the comparisons.
    let mut prev = start;
    let mut t = 0.0_f32;
    for _ in 0..(20.0 * fps) as usize {
        app.update();
        let now = app.world().get::<Transform>(ball).unwrap().translation;
        let dt = app.world().resource::<Time>().delta_secs();
        t += dt;
        if depth(now) <= 0.0 && depth(prev) > 0.0 {
            // Interpolate both the spot and the moment within the frame.
            let f = depth(prev) / (depth(prev) - depth(now));
            return (prev.lerp(now, f), t - dt * (1.0 - f));
        }
        prev = now;
    }
    panic!("{fps} fps: the ball never got there");
}

/// Where (ground plane) and when a batted ball first comes down to y = 0.
fn carry_at(fps: f64, ball: (Vec3, Vec3, Vec3)) -> (Vec3, f32) {
    let (spot, t) = fly_at(fps, ball, true, |p| p.y);
    (spot.with_y(0.0), t)
}

/// Where and when a pitch crosses the front of the plate (z = 0).
fn plate_at(fps: f64, kind: crate::game::rules::PitchKind) -> (Vec3, f32) {
    let start = crate::game::rules::mound_reset_pos(crate::game::rules::PITCH_DISTANCE);
    let vel = crate::game::rules::pitch_velocity_kind(
        kind,
        Vec2::ZERO,
        crate::game::rules::PITCH_DISTANCE,
        1.0,
    );
    fly_at(fps, (start, vel, kind.spin()), false, |p| p.z)
}

#[test]
fn a_fly_ball_carries_the_same_at_any_frame_rate() {
    for (speed, launch, yaw) in LAUNCHES {
        let ball = batted(speed, launch, yaw);
        let (ref_spot, ref_t) = carry_at(240.0, ball);
        for fps in [20.0, 30.0, 60.0, 144.0] {
            let (spot, t) = carry_at(fps, ball);
            let gap = spot.distance(ref_spot);
            // The flight clock makes the path itself identical; what is
            // left is reading the landing off frames (linear within one).
            // Per-frame drag and Magnus put this at 0.2 m.
            assert!(
                gap < 0.02,
                "{speed} m/s at {launch}°: {fps} fps lands {gap:.2} m from 240 fps"
            );
            assert!(
                (t - ref_t).abs() < 0.002,
                "{speed} m/s at {launch}°: {fps} fps hangs {t:.3} s vs {ref_t:.3} s"
            );
        }
    }
}

/// Fielders, the landing ring and the cameras all chase
/// `rules::predict_landing_from`; the live ball must come down there.
#[test]
fn the_flight_lands_where_fielders_predict_it() {
    for (speed, launch, yaw) in LAUNCHES {
        let ball @ (start, vel, spin) = batted(speed, launch, yaw);
        let (predicted, _) = crate::game::rules::predict_landing_from(
            start,
            vel,
            spin,
            BALL_DRAG_FACTOR,
            MAGNUS_FACTOR,
            Vec3::ZERO,
        );
        for fps in [30.0, 60.0, 240.0] {
            let (spot, _) = carry_at(fps, ball);
            let gap = spot.distance(predicted);
            assert!(
                // The predictor takes the first 120 Hz sample at or below the
                // ground, so it can overshoot by one step (~0.2 m); 0.4 m
                // leaves room for that and still catches a spin mismatch (2.4 m).
                gap < 0.4,
                "{speed} m/s at {launch}°: {fps} fps lands {gap:.2} m from the prediction"
            );
        }
    }
}

/// A breaking pitch bends the same at any frame rate: the flight clock, not
/// the frame, integrates its Magnus. Once applied per frame, a curveball
/// dropped 1.5 cm less at 60 fps than at 240 and 3.2 cm less at 20.
#[test]
fn a_breaking_pitch_crosses_the_plate_the_same_at_any_frame_rate() {
    use crate::game::rules::PitchKind;
    for kind in [
        PitchKind::Fastball,
        PitchKind::Curveball,
        PitchKind::Slider,
        PitchKind::Sinker,
        PitchKind::Changeup,
    ] {
        let (ref_spot, ref_t) = plate_at(240.0, kind);
        for fps in [20.0, 30.0, 60.0, 100.0, 144.0] {
            let (spot, t) = plate_at(fps, kind);
            let gap = spot.distance(ref_spot);
            assert!(
                gap < 0.005,
                "{kind:?}: {fps} fps crosses the plate {:.1} cm from 240 fps",
                gap * 100.0
            );
            assert!(
                (t - ref_t).abs() < 0.001,
                "{kind:?}: {fps} fps reaches the plate in {t:.4} s vs {ref_t:.4} s"
            );
        }
    }
}

/// Something else moving the ball (a carom, a catch, a reset) takes it off
/// the flight clock and gives it back its gravity.
#[test]
fn a_moved_ball_leaves_the_flight_clock() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        bevy::asset::AssetPlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::scene::ScenePlugin,
        RapierPhysicsPlugin::<NoUserData>::default(),
        crate::game::physics_clock::PhysicsClockPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )))
    .init_resource::<crate::game::rules::Wind>();
    app.add_systems(Update, (fly_on_clock, apply_drag, apply_magnus).chain());
    let (start, vel, spin) = batted(40.0, 30.0, 0.0);
    let ball = app
        .world_mut()
        .spawn((
            Baseball,
            InFlight,
            Batted,
            Aloft::launch(start, vel, spin),
            Transform::from_translation(start),
            RigidBody::Dynamic,
            Collider::ball(BALL_RADIUS),
            GravityScale(1.0),
            Velocity {
                linvel: vel,
                angvel: spin,
            },
        ))
        .id();
    for _ in 0..10 {
        app.update();
    }
    assert!(
        app.world().get::<Aloft>(ball).is_some(),
        "a free flight stays on the clock"
    );
    assert_eq!(app.world().get::<GravityScale>(ball).unwrap().0, 0.0);
    // A fielder gloves it.
    app.world_mut().get_mut::<Velocity>(ball).unwrap().linvel = Vec3::ZERO;
    app.update();
    app.update();
    assert!(
        app.world().get::<Aloft>(ball).is_none(),
        "the catch ends the flight clock"
    );
    assert_eq!(app.world().get::<GravityScale>(ball).unwrap().0, 1.0);
}
