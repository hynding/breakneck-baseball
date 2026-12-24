//! Unit tests for [`super`] — the pitch module.

use super::super::test_support::*;
use super::super::{BALL_RADIUS_M, PLATE_HALF_WIDTH_M};
use super::*;
use crate::game::ball::BALL_DRAG_FACTOR;

/// Simulates a full pitch flight with the same gravity + drag + Magnus
/// model the live ball uses (`ball::apply_drag` / `ball::apply_magnus`),
/// returning the plate-crossing point. Locks the balance constants to
/// observable behaviour: if a model change makes centre pitches become
/// balls, these fail instead of the gameplay quietly degrading.
fn simulate_pitch(kind: PitchKind, aim: Vec2) -> Vec2 {
    let pitch_distance = std_field().pitch_distance;
    let mut pos = mound_reset_pos(pitch_distance);
    let mut vel = pitch_velocity_kind(kind, aim, pitch_distance, 1.0);
    let spin = kind.spin();
    let dt = 1.0 / 240.0;

    while pos.z > 0.0 {
        let speed = vel.length();
        vel += -BALL_DRAG_FACTOR * speed * vel * dt;
        vel += crate::game::ball::MAGNUS_FACTOR * spin.cross(vel) * dt;
        vel.y -= GRAVITY * dt;
        pos += vel * dt;
        assert!(pos.y > 0.0, "pitch hit the ground before the plate");
    }
    Vec2::new(pos.x, pos.y)
}

/// The called zone follows the MLB rulebook (docs/BASEBALL.md, "Strike
/// zone"): plate width plus the any-part-of-the-ball allowance each
/// side, knee hollow to the stance midpoint for the 1.85 m rig.
#[test]
fn zone_is_plate_width_plus_ball_allowance() {
    assert!((ZONE_HALF_WIDTH - (PLATE_HALF_WIDTH_M + BALL_RADIUS_M)).abs() < 1e-6);
    // Just below the rig's kneecap, and the rulebook shoulders/pants
    // midpoint read off the rig skeleton (0.45 and 1.275 for the
    // authored 1.85 m rig — see the consts' derivation).
    assert!((ZONE_LOW - 0.45).abs() < 1e-6);
    assert!((ZONE_HIGH - 1.275).abs() < 1e-6);
    // `ball::BALL_RADIUS` is a `pub use` shim back to this const (Task
    // 15 collapsed the former duplicate) — this pins that it still
    // resolves to the same value if that ever changes.
    assert!((BALL_RADIUS_M - crate::game::ball::BALL_RADIUS).abs() < 1e-9);
}

/// Neutral aim throws to the middle of the *current* zone — the aim map
/// may never drift off the zone the umpire calls. `pitch_velocity_kind`
/// is a gravity-only solve, so the check is exact (spin/drag bend is the
/// kinds' character on top, covered by the flight sims below).
#[test]
fn neutral_aim_targets_zone_middle() {
    let kind = PitchKind::Changeup;
    let v = pitch_velocity_kind(kind, Vec2::ZERO, 18.44, 1.0);
    let flight = 18.44 / kind.speed();
    let start = mound_reset_pos(18.44);
    let y_at_plate = start.y + v.y * flight - 0.5 * GRAVITY * flight * flight;
    assert!(
        (y_at_plate - (ZONE_LOW + ZONE_HIGH) / 2.0).abs() < 0.02,
        "neutral aim crosses at y {y_at_plate}, zone middle is {}",
        (ZONE_LOW + ZONE_HIGH) / 2.0
    );
    assert!(v.x.abs() < 0.05);
}

#[test]
fn every_kind_centre_aimed_is_a_strike() {
    for kind in [
        PitchKind::Fastball,
        PitchKind::Curveball,
        PitchKind::Changeup,
        PitchKind::Slider,
        PitchKind::Sinker,
    ] {
        let cross = simulate_pitch(kind, Vec2::ZERO);
        assert!(
            is_in_zone(cross),
            "{kind:?} crossed at ({:.2}, {:.2}) — outside the zone",
            cross.x,
            cross.y
        );
    }
}

#[test]
fn backspin_rides_and_topspin_dives() {
    let fast = simulate_pitch(PitchKind::Fastball, Vec2::ZERO);
    let curve = simulate_pitch(PitchKind::Curveball, Vec2::ZERO);
    assert!(
        fast.y > curve.y + 0.15,
        "fastball {fast:?} vs curveball {curve:?}"
    );
}

#[test]
fn aim_maps_to_kinds_per_spec() {
    assert_eq!(
        PitchKind::from_aim(Vec2::new(0.0, 1.0)),
        PitchKind::Fastball
    );
    assert_eq!(
        PitchKind::from_aim(Vec2::new(0.0, -1.0)),
        PitchKind::Curveball
    );
    assert_eq!(PitchKind::from_aim(Vec2::ZERO), PitchKind::Changeup);
    assert_eq!(PitchKind::from_aim(Vec2::new(-1.0, 0.0)), PitchKind::Slider);
    assert_eq!(PitchKind::from_aim(Vec2::new(1.0, 0.0)), PitchKind::Sinker);
    // The dominant axis wins a diagonal.
    assert_eq!(
        PitchKind::from_aim(Vec2::new(0.4, 0.9)),
        PitchKind::Fastball
    );
    assert_eq!(PitchKind::from_aim(Vec2::new(-0.9, 0.4)), PitchKind::Slider);
}

#[test]
fn slider_sweeps_in_and_sinker_runs_away() {
    let neutral = simulate_pitch(PitchKind::Changeup, Vec2::ZERO);
    let slider = simulate_pitch(PitchKind::Slider, Vec2::ZERO);
    let sinker = simulate_pitch(PitchKind::Sinker, Vec2::ZERO);
    // The batter stands at +X: the slider breaks toward him, the sinker
    // runs away, and the sinker also finishes below the slider.
    assert!(
        slider.x > neutral.x + 0.08,
        "slider {slider:?} vs {neutral:?}"
    );
    assert!(
        sinker.x < neutral.x - 0.08,
        "sinker {sinker:?} vs {neutral:?}"
    );
}

#[test]
fn full_inside_fastball_plunks_the_batter() {
    // Max inside aim (stick-left: the batter's box is on the +X /
    // screen-left side) crosses inside the batter's body window.
    let cross = simulate_pitch(PitchKind::Fastball, Vec2::new(-1.0, 0.0));
    assert!(
        hits_batter(cross, Bats::Right),
        "crossing ({:.2}, {:.2}) should hit the batter",
        cross.x,
        cross.y
    );
    assert!(!is_in_zone(cross));
}

#[test]
fn batter_window_boundaries() {
    assert!(hits_batter(Vec2::new(0.6, 1.0), Bats::Right));
    assert!(!hits_batter(Vec2::new(0.4, 1.0), Bats::Right)); // inside pitch, no contact
    assert!(!hits_batter(Vec2::new(-0.6, 1.0), Bats::Right)); // away side — no batter there
    assert!(!hits_batter(Vec2::new(0.6, 2.2), Bats::Right)); // sails over his head
    // A lefty stands on the other side of the plate.
    assert!(hits_batter(Vec2::new(-0.6, 1.0), Bats::Left));
    assert!(!hits_batter(Vec2::new(0.6, 1.0), Bats::Left));
}

#[test]
fn hit_by_pitch_forces_like_a_walk() {
    let mut score = ScoreBoard {
        balls: 1,
        strikes: 2,
        top_of_inning: true,
        ..Default::default()
    };
    let mut bases = loaded();
    assert_eq!(hit_by_pitch(&mut score, &mut bases), 1);
    assert_eq!(score.away_runs, 1);
    assert_eq!((score.balls, score.strikes), (0, 0));
    assert_eq!(bases, loaded());
}

#[test]
fn hit_spin_pulls_toward_the_spray_side() {
    let pulled = hit_spin(Vec3::new(10.0, 8.0, 20.0));
    let oppo = hit_spin(Vec3::new(-10.0, 8.0, 20.0));
    assert!(pulled.y * oppo.y < 0.0, "sidespin should flip with spray");
}

// ── Wild pitches ──────────────────────────────────────────────────────────

#[test]
fn only_a_pitch_in_the_dirt_or_out_of_reach_gets_by() {
    assert!(!gets_by_catcher(Vec2::new(0.0, 0.8)));
    assert!(!gets_by_catcher(Vec2::new(0.5, 0.3)));
    assert!(gets_by_catcher(Vec2::new(0.0, WILD_PITCH_LOW_M - 0.01)));
    assert!(gets_by_catcher(Vec2::new(-WILD_PITCH_WIDE_M - 0.01, 0.9)));
    assert!(gets_by_catcher(Vec2::new(WILD_PITCH_WIDE_M + 0.01, 0.9)));
}

#[test]
fn a_wild_pitch_moves_every_runner_up_one() {
    let mut score = ScoreBoard {
        balls: 2,
        strikes: 1,
        ..Default::default()
    };
    let mut bases = with(&[0, 2]);
    assert_eq!(wild_pitch(&mut score, &mut bases), 1);
    assert_eq!(bases, with(&[1]));
    assert_eq!(score.away_runs + score.home_runs, 1);
    // The count stands: the pitch was already called.
    assert_eq!((score.balls, score.strikes), (2, 1));
}

// ── Bunts ─────────────────────────────────────────────────────────────────

#[test]
fn a_squared_batter_reaches_strikes_and_near_misses_only() {
    let middle = (ZONE_LOW + ZONE_HIGH) / 2.0;
    assert!(bunt_reaches(Vec2::new(0.0, middle)));
    assert!(bunt_reaches(Vec2::new(
        BUNT_REACH_X - 0.01,
        ZONE_LOW - 0.05
    )));
    assert!(!bunt_reaches(Vec2::new(BUNT_REACH_X + 0.05, middle)));
    assert!(!bunt_reaches(Vec2::new(
        0.0,
        ZONE_LOW - BUNT_REACH_Y - 0.05
    )));
    assert!(!bunt_reaches(Vec2::new(
        0.0,
        ZONE_HIGH + BUNT_REACH_Y + 0.05
    )));
}

#[test]
fn bunts_go_down_the_third_base_line_unless_pushed_to_first() {
    // Third base is world +X, first base −X.
    let third = bunt_velocity(0.0);
    let first = bunt_velocity(1.0);
    assert!(third.x > 0.0 && first.x < 0.0);
    assert!(third.z > 0.0 && first.z > 0.0, "fair, out in front");
    assert!(third.y < 0.0, "chopped down into the grass");
    assert!((third.length() - BUNT_SPEED).abs() < 1e-3);
}

// ── Dropped third strike ──────────────────────────────────────────────────

#[test]
fn only_a_pitch_in_the_dirt_drops_strike_three() {
    // A chased curveball at the knees is held; one in the dirt is not.
    assert!(!drops_third_strike(Vec2::new(0.0, ZONE_LOW - 0.1), false));
    assert!(drops_third_strike(
        Vec2::new(0.0, WILD_PITCH_LOW_M - 0.05),
        false
    ));
}

#[test]
fn an_occupied_first_base_takes_the_dropped_third_away() {
    // With first occupied the batter is out even if the ball gets away.
    assert!(!drops_third_strike(
        Vec2::new(0.0, WILD_PITCH_LOW_M - 0.05),
        true
    ));
}

// ── Keyboard pitch aim ────────────────────────────────────────────────────

#[test]
fn a_key_throws_the_pitch_it_names_to_the_edge_of_the_zone() {
    for kind in [
        PitchKind::Fastball,
        PitchKind::Curveball,
        PitchKind::Slider,
        PitchKind::Sinker,
        PitchKind::Changeup,
    ] {
        // The key's raw aim is all-or-nothing on the pitch's axis.
        let key = kind.canonical_aim() / 0.6;
        let thrown = key_pitch_aim(key, true);
        assert_eq!(PitchKind::from_aim(thrown), kind);
        assert_eq!(thrown, key * KEY_PITCH_AIM, "{kind:?}");
        // Inside the limit the CPU keeps so as not to throw at the batter.
        assert!(thrown.x >= -0.45, "{kind:?} aimed at the batter: {thrown}");
    }
    // Two keys at once arrive clamped to the unit circle (0.71 each): both
    // axes are still pulled in to the key distance.
    let up_and_in = key_pitch_aim(Vec2::new(-1.0, 1.0).normalize(), true);
    assert_eq!(up_and_in, Vec2::new(-KEY_PITCH_AIM, KEY_PITCH_AIM));
}

#[test]
fn a_touch_drag_with_a_little_drift_stays_the_pitch_it_meant() {
    // A thumb dragging up wanders a few pixels sideways: still a fastball,
    // not a slider.
    let thrown = key_pitch_aim(Vec2::new(-0.12, 0.99), true);
    assert_eq!(thrown, Vec2::new(0.0, KEY_PITCH_AIM));
    assert_eq!(PitchKind::from_aim(thrown), PitchKind::Fastball);
}

#[test]
fn a_keys_fastball_is_called_up_and_thrown_at_the_letters() {
    let (at, kind) = key_pitch(Vec2::new(0.0, 1.0), true, AUTHORED_ARM);
    assert_eq!(kind, PitchKind::Fastball);
    assert_eq!(at, Vec2::new(0.0, KEY_FASTBALL_Y));
    // A stick's aim is still the location and the call at once.
    let stick = Vec2::new(0.0, 0.9);
    assert_eq!(
        key_pitch(stick, false, AUTHORED_ARM),
        (stick, PitchKind::Fastball)
    );
}

#[test]
fn a_stick_keeps_its_full_deflection() {
    // The waste pitch off the plate is a stick's to throw.
    let full = Vec2::new(-1.0, 0.0);
    assert_eq!(key_pitch_aim(full, false), full);
    let feather = Vec2::new(0.2, -0.4);
    assert_eq!(key_pitch_aim(feather, false), feather);
}

#[test]
fn a_keyboard_slider_no_longer_starts_at_the_batter() {
    // Full deflection aims 0.6 m off the middle of the plate (the batter's
    // body); a key's slider aims inside the full-deflection mark by the
    // key factor.
    let d = 18.44;
    let full = pitch_velocity_kind(PitchKind::Slider, Vec2::new(-1.0, 0.0), d, 1.0);
    let key = pitch_velocity_kind(
        PitchKind::Slider,
        key_pitch_aim(Vec2::new(-1.0, 0.0), true),
        d,
        1.0,
    );
    assert!(key.x.abs() < full.x.abs() * 0.75, "{} vs {}", key.x, full.x);
}

#[test]
fn the_other_arm_throws_the_mirror_image() {
    let other = match AUTHORED_ARM {
        Throws::Left => Throws::Right,
        Throws::Right => Throws::Left,
    };
    for kind in [
        PitchKind::Fastball,
        PitchKind::Curveball,
        PitchKind::Changeup,
        PitchKind::Slider,
        PitchKind::Sinker,
    ] {
        let a = kind.spin_for(AUTHORED_ARM);
        let b = kind.spin_for(other);
        assert_eq!(a, kind.spin());
        assert_eq!((b.x, b.y, b.z), (a.x, -a.y, -a.z), "{kind:?}");
        // Each pitch is called toward its own break, mirrored too.
        let aim = kind.canonical_aim_for(other);
        assert_eq!(PitchKind::called(aim, other), kind);
        assert_eq!(aim.x, -kind.canonical_aim().x);
    }
    // The slider's sweep goes to the glove side: −X for a right-hander,
    // +X for a lefty (a −Y spin sweeps a −Z pitch toward +X).
    assert!(PitchKind::Slider.spin_for(Throws::Left).y < 0.0);
    assert!(PitchKind::Slider.spin_for(Throws::Right).y > 0.0);
}
