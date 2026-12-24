//! Unit tests for [`super`] — the contact module.

use super::super::test_support::*;
use super::super::{hit_spin, hit_velocity, predict_landing};
use super::*;
use crate::game::ball::BALL_DRAG_FACTOR;
use crate::game::variant::BattingTuning;

// ── Classification ────────────────────────────────────────────────────────

#[test]
fn deep_drive_over_the_fence_is_a_home_run() {
    let vel = vel_at(32.0, 50.0);
    let (landing, _) = predict_landing(
        vel,
        hit_spin(vel),
        BALL_DRAG_FACTOR,
        crate::game::ball::MAGNUS_FACTOR,
        Vec3::ZERO,
    );
    assert_eq!(
        classify_contact(landing, &std_field()),
        ContactKind::HomeRun
    );
}

#[test]
fn balls_short_of_the_fence_stay_live() {
    let vel = vel_at(30.0, 30.0);
    let (landing, _) = predict_landing(
        vel,
        hit_spin(vel),
        BALL_DRAG_FACTOR,
        crate::game::ball::MAGNUS_FACTOR,
        Vec3::ZERO,
    );
    assert_eq!(
        classify_contact(landing, &std_field()),
        ContactKind::Live { fair: true }
    );
}

#[test]
fn pulled_way_foul_projects_foul() {
    // Mostly sideways: |x| > z → outside the standard 45° fair wedge.
    let (landing, _) = predict_landing(Vec3::new(30.0, 8.0, 5.0), Vec3::ZERO, 0.0, 0.0, Vec3::ZERO);
    assert_eq!(
        classify_contact(landing, &std_field()),
        ContactKind::Live { fair: false }
    );
}

// ── Baserunning reads after contact ───────────────────────────────────────

/// Predicted landing + hang time for a launch angle/speed, run through the
/// same flight model the live ball uses (so the thresholds are calibrated
/// against real trajectories, not hand-picked numbers).
fn flight(launch_deg: f32, speed: f32, spray_deg: f32) -> (Vec3, f32) {
    let vel = vel_spray(launch_deg, speed, spray_deg);
    predict_landing(
        vel,
        hit_spin(vel),
        BALL_DRAG_FACTOR,
        crate::game::ball::MAGNUS_FACTOR,
        Vec3::ZERO,
    )
}

#[test]
fn contact_class_topped_ball_is_a_grounder() {
    // A ball hit nearly flat is on the ground almost at once.
    let (landing, hang) = flight(2.0, 20.0, 0.0);
    assert!(hang < GROUNDER_HANG_SECS, "hang {hang}");
    assert_eq!(
        contact_class(landing, hang, &std_field()),
        ContactClass::Grounder
    );
}

#[test]
fn contact_class_can_of_corn_is_a_catchable_fly() {
    // A high, shallow pop hangs a long time but lands in the infield/short
    // outfield — catchable, but no tag-up value.
    let (landing, hang) = flight(60.0, 24.0, 0.0);
    assert!(hang >= GROUNDER_HANG_SECS, "hang {hang}");
    assert_eq!(
        contact_class(landing, hang, &std_field()),
        ContactClass::CatchableFly
    );
}

#[test]
fn contact_class_deep_drive_is_a_deep_fly() {
    // A long carry to the warning track: catchable, and deep enough that a
    // runner tags up.
    let (landing, hang) = flight(30.0, 40.0, 0.0);
    assert!(hang >= GROUNDER_HANG_SECS, "hang {hang}");
    assert!(
        Vec2::new(landing.x, landing.z).length() >= TAG_UP_MIN_DIST,
        "landing {landing:?}"
    );
    assert_eq!(
        contact_class(landing, hang, &std_field()),
        ContactClass::DeepFly
    );
}

#[test]
fn landed_past_infield_reads_the_infield_gather_radius() {
    let field = std_field();
    // Well short of the infield-gather radius: an infield chopper, not
    // through.
    let shallow = Vec3::new(0.0, 0.0, 10.0);
    assert!(!landed_past_infield(shallow, &field), "shallow {shallow:?}");
    // Comfortably beyond it: a ball through to the outfield grass.
    let deep = Vec3::new(0.0, 0.0, INFIELD_GATHER_RADIUS * field.hit_scale + 5.0);
    assert!(landed_past_infield(deep, &field), "deep {deep:?}");
    // Exactly at the boundary counts as past (>=, matching the gather
    // race's own "infield" cutoff).
    let boundary = Vec3::new(0.0, 0.0, INFIELD_GATHER_RADIUS * field.hit_scale);
    assert!(
        landed_past_infield(boundary, &field),
        "boundary {boundary:?}"
    );
}

#[test]
fn two_outs_everyone_runs_on_contact() {
    for class in [
        ContactClass::Grounder,
        ContactClass::CatchableFly,
        ContactClass::DeepFly,
    ] {
        for forced in [false, true] {
            assert_eq!(runner_break(2, forced, class), RunnerBreak::GoNow);
        }
    }
}

#[test]
fn forced_grounder_goes_and_unforced_grounder_reads() {
    assert_eq!(
        runner_break(0, true, ContactClass::Grounder),
        RunnerBreak::GoNow
    );
    assert_eq!(
        runner_break(1, false, ContactClass::Grounder),
        RunnerBreak::Halfway
    );
}

#[test]
fn catchable_fly_goes_halfway_regardless_of_force() {
    assert_eq!(
        runner_break(0, false, ContactClass::CatchableFly),
        RunnerBreak::Halfway
    );
    assert_eq!(
        runner_break(1, true, ContactClass::CatchableFly),
        RunnerBreak::Halfway
    );
}

#[test]
fn deep_fly_tags_up_with_fewer_than_two_outs() {
    assert_eq!(
        runner_break(0, false, ContactClass::DeepFly),
        RunnerBreak::TagUp
    );
    assert_eq!(
        runner_break(1, true, ContactClass::DeepFly),
        RunnerBreak::TagUp
    );
}

// ── Contact quality ─────────────────────────────────────────────────────

#[test]
fn pci_dead_center_keeps_full_windows() {
    let r = Ruleset {
        batting: BattingTuning {
            perfect_ms: 40.0,
            solid_ms: 90.0,
            foul_ms: 130.0,
            pci_radius_m: 0.20,
            ..std_rules().batting
        },
        ..std_rules()
    };
    assert_eq!(pci_contact_quality(30.0, 0.0, &r), ContactQuality::Perfect);
    assert_eq!(pci_contact_quality(80.0, 0.0, &r), ContactQuality::Solid);
}

#[test]
fn pci_at_radius_perfect_vanishes_and_solid_halves() {
    let r = Ruleset {
        batting: BattingTuning {
            perfect_ms: 40.0,
            solid_ms: 90.0,
            foul_ms: 130.0,
            pci_radius_m: 0.20,
            ..std_rules().batting
        },
        ..std_rules()
    };
    assert_eq!(pci_contact_quality(10.0, 0.20, &r), ContactQuality::Solid); // no Perfect left
    assert_eq!(pci_contact_quality(80.0, 0.20, &r), ContactQuality::Weak); // outside solid/2=45 → clipped
    assert_eq!(pci_contact_quality(40.0, 0.20, &r), ContactQuality::Solid); // inside 45
}

#[test]
fn pci_beyond_radius_caps_at_foul_tip() {
    let r = Ruleset {
        batting: BattingTuning {
            perfect_ms: 40.0,
            solid_ms: 90.0,
            foul_ms: 130.0,
            pci_radius_m: 0.20,
            ..std_rules().batting
        },
        ..std_rules()
    };
    assert_eq!(pci_contact_quality(10.0, 0.35, &r), ContactQuality::FoulTip);
    assert_eq!(pci_contact_quality(200.0, 0.35, &r), ContactQuality::Whiff);
    // timing still whiffs
}

#[test]
fn pci_aim_signs_loft_and_pull() {
    // Cursor UNDER the ball (offset.y negative) undercuts → lofts (aim.y +).
    assert!(pci_aim(Vec2::new(0.0, -0.1)).y > 0.0);
    // Cursor toward +x of the ball: same sense as raw aim.x (the −X pull
    // negation happens inside hit_velocity, exactly as for raw aim).
    assert!(pci_aim(Vec2::new(0.1, 0.0)).x > 0.0);
    // Saturates to the aim domain.
    assert!(pci_aim(Vec2::new(9.0, -9.0)).length() <= std::f32::consts::SQRT_2 + 1e-5);
}

#[test]
fn contact_quality_windows_are_data_driven() {
    // Explicit windows pin the dt→quality *mapping* independent of the
    // shipped Standard tuning: those numbers live in `variant.rs` and are
    // the B7 balance harness's to move (tests/balance_sim.rs), so this test
    // must not double as a snapshot of them.
    let r = Ruleset {
        batting: BattingTuning {
            perfect_ms: 40.0,
            solid_ms: 90.0,
            foul_ms: 140.0,
            ..std_rules().batting
        },
        ..std_rules()
    };
    use ContactQuality::*;
    assert_eq!(contact_quality(0.0, &r), Perfect);
    assert_eq!(contact_quality(-39.9, &r), Perfect);
    assert_eq!(contact_quality(40.1, &r), Solid);
    assert_eq!(contact_quality(-90.0, &r), Solid);
    assert_eq!(contact_quality(90.1, &r), FoulTip);
    assert_eq!(contact_quality(-140.0, &r), FoulTip);
    assert_eq!(contact_quality(140.1, &r), Whiff);
    assert_eq!(contact_quality(999.0, &r), Whiff);
}

#[test]
fn perfect_contact_is_faster_than_solid() {
    let r = std_rules();
    // Identical base vector, different quality: Perfect's exit multiplier
    // must beat Solid's (whatever the shipped tuning sets them to, Perfect
    // is always the harder-hit ball — see `variant.rs`/tests/balance_sim.rs).
    let base = hit_velocity(0.0, Vec2::ZERO, &r.batting);
    let perfect = apply_contact_quality(base, ContactQuality::Perfect, 0.0, Bats::Right, &r);
    let solid = apply_contact_quality(base, ContactQuality::Solid, 0.0, Bats::Right, &r);
    assert!(perfect.length() > solid.length());
    // Dead-on (dt = 0) leaves the launch *direction* untouched — the
    // quality only scales exit speed, it doesn't add pull yaw at zero
    // timing error. (Magnitude is scaled by the exit multiplier, which the
    // balance tuning may set to anything, so compare directions.)
    assert!((solid.normalize() - base.normalize()).length() < 1e-4);
}

#[test]
fn early_contact_pulls_toward_minus_x() {
    let r = std_rules();
    // A straightaway base vector (aim.x = 0, contact on the plate): purely
    // +Z, no side component.
    let base = hit_velocity(0.0, Vec2::ZERO, &r.batting);
    assert!(base.x.abs() < 1e-4, "base swing must start straightaway");
    // Early (negative dt) is the right-handed batter's pull: −X.
    let early = apply_contact_quality(base, ContactQuality::Solid, -80.0, Bats::Right, &r);
    assert!(
        early.x < 0.0,
        "an early swing must pull toward −X (got x = {})",
        early.x
    );
    // Late (positive dt) pushes the opposite way: +X.
    let late = apply_contact_quality(base, ContactQuality::Solid, 80.0, Bats::Right, &r);
    // A left-hander's early swing pulls the other way.
    let lefty_early = apply_contact_quality(base, ContactQuality::Solid, -80.0, Bats::Left, &r);
    assert!((lefty_early.x + early.x).abs() < 1e-4 && (lefty_early.z - early.z).abs() < 1e-4);
    assert!(
        late.x > 0.0,
        "a late swing must push toward +X (got x = {})",
        late.x
    );
}

#[test]
fn exit_speed_is_a_continuum_over_the_timing_window() {
    let r = std_rules();
    let b = &r.batting;
    let dead_on = hit_velocity(0.0, Vec2::ZERO, b).length();
    let perfect_edge = hit_velocity(b.perfect_ms, Vec2::ZERO, b).length();
    let solid_edge = hit_velocity(b.solid_ms, Vec2::ZERO, b).length();
    let foul_edge = hit_velocity(b.foul_ms, Vec2::ZERO, b).length();
    // Strictly falling with |dt|, early and late alike, and never collapsing
    // to one floor value inside the Solid window (the old metres-based model
    // bottomed out within ~30 ms, so every Solid swing was the same dribbler).
    assert!(dead_on > perfect_edge && perfect_edge > solid_edge && solid_edge > foul_edge);
    assert!(
        solid_edge > 0.55 * dead_on,
        "Solid-edge contact must stay a real batted ball"
    );
    // Symmetric in |dt| — from a chopper aim, so the early tilt stays under
    // the loft fade (which deliberately costs an under-the-ball pop-up its
    // carry; `home_run_carry_tops_out_short_of_500_ft`).
    let chop = Vec2::new(0.0, -1.0);
    let early = hit_velocity(-b.solid_ms, chop, b).length();
    let late = hit_velocity(b.solid_ms, chop, b).length();
    assert!(
        (early - late).abs() < 1e-3,
        "symmetric in |dt|: {early} vs {late}"
    );
    let pop = hit_velocity(-b.solid_ms, Vec2::ZERO, b).length();
    assert!(pop < late, "an early pop-up loses carry to the loft fade");
}

#[test]
fn early_contact_lifts_and_late_contact_tops_the_ball() {
    let r = std_rules();
    let b = &r.batting;
    let launch = |dt: f32| {
        let v = hit_velocity(dt, Vec2::ZERO, b);
        v.y.atan2(v.z).to_degrees()
    };
    assert!(
        launch(-b.solid_ms) > launch(0.0),
        "early swings get under the ball"
    );
    assert!(launch(b.solid_ms) < launch(0.0), "late swings top the ball");
    assert!(
        launch(b.solid_ms) < 8.0,
        "a Solid-edge late swing is a grounder"
    );
}

/// Carry in feet of a Perfect swing at `dt_ms` with launch aim `aim`, through
/// the same flight model as the live ball.
fn perfect_carry_ft(dt_ms: f32, aim: Vec2) -> f32 {
    let r = std_rules();
    let base = hit_velocity(dt_ms, aim, &r.batting);
    let v = apply_contact_quality(base, ContactQuality::Perfect, dt_ms, Bats::Right, &r);
    let (landing, _) = predict_landing(
        v,
        hit_spin(v),
        BALL_DRAG_FACTOR,
        crate::game::ball::MAGNUS_FACTOR,
        Vec3::ZERO,
    );
    Vec2::new(landing.x, landing.z).length() / 0.3048
}

/// Home-run distance (per docs/BASEBALL.md, "Home run distance"): the very
/// best swing the game allows — dead-on, at any launch aim, anywhere in the
/// Perfect window — is a rare 480 ft moonshot, never a 500 ft one. Before
/// the loft fade a full stick-up uppercut swung a touch early carried
/// ~525 ft every time.
#[test]
fn home_run_carry_tops_out_short_of_500_ft() {
    let b = std_rules().batting;
    let mut longest = 0.0_f32;
    for aim_step in -10..=10 {
        for dt_step in -8..=8 {
            let dt = b.perfect_ms * dt_step as f32 / 8.0;
            let aim = Vec2::new(0.0, aim_step as f32 / 10.0);
            longest = longest.max(perfect_carry_ft(dt, aim));
        }
    }
    assert!(
        (460.0..500.0).contains(&longest),
        "longest Perfect carry {longest:.0} ft"
    );
    // A dead-on line-drive-to-fly aim is still a no-doubter.
    assert!(perfect_carry_ft(0.0, Vec2::new(0.0, 0.7)) > 420.0);
}

/// The power grade (per docs/BASEBALL.md, "Player ratings") stretches that
/// ceiling only a little: the longest drive an 80 power hitter can hit stays
/// near the ~505 ft Statcast record, and a 20 still reaches the seats.
#[test]
fn the_power_grade_moves_the_longest_drive_only_a_little() {
    let b = std_rules().batting;
    let longest = |power: u8| {
        let factor = crate::game::roster::Ratings {
            power,
            ..Default::default()
        }
        .power_factor();
        let mut best = 0.0_f32;
        for aim_step in -10..=10 {
            for dt_step in -8..=8 {
                let dt = b.perfect_ms * dt_step as f32 / 8.0;
                let aim = Vec2::new(0.0, aim_step as f32 / 10.0);
                let r = std_rules();
                let v = apply_contact_quality(
                    hit_velocity(dt, aim, &r.batting),
                    ContactQuality::Perfect,
                    dt,
                    Bats::Right,
                    &r,
                ) * factor;
                let (landing, _) = predict_landing(
                    v,
                    hit_spin(v),
                    BALL_DRAG_FACTOR,
                    crate::game::ball::MAGNUS_FACTOR,
                    Vec3::ZERO,
                );
                best = best.max(Vec2::new(landing.x, landing.z).length() / 0.3048);
            }
        }
        best
    };
    let (weak, avg, strong) = (longest(20), longest(50), longest(80));
    assert!(strong > avg + 15.0, "80 power {strong:.0} vs {avg:.0}");
    assert!(strong < 525.0, "80 power longest {strong:.0} ft");
    assert!(weak > 420.0, "20 power longest {weak:.0} ft");
}

// ── Park zones (front yard) ───────────────────────────────────────────────

fn yard_flight(speed: f32, launch_deg: f32, yaw_deg: f32) -> FlightTrace {
    let (l, y) = (launch_deg.to_radians(), yaw_deg.to_radians());
    let vel = Vec3::new(y.sin() * l.cos(), l.sin(), y.cos() * l.cos()) * speed;
    super::super::predict_flight(
        vel,
        hit_spin(vel),
        BALL_DRAG_FACTOR,
        crate::game::ball::MAGNUS_FACTOR,
        Vec3::ZERO,
        &crate::game::variant::VariantId::FrontYard.field().zones,
    )
}

#[test]
fn zoneless_park_classifies_a_flight_exactly_as_before() {
    let field = std_field();
    assert!(field.zones.is_empty());
    for (speed, deg) in [(20.0, 20.0), (32.0, 50.0), (45.0, 30.0), (55.0, 25.0)] {
        let vel = vel_at(deg, speed);
        let spin = hit_spin(vel);
        let (landing, hang) = predict_landing(
            vel,
            spin,
            BALL_DRAG_FACTOR,
            crate::game::ball::MAGNUS_FACTOR,
            Vec3::ZERO,
        );
        let trace = super::super::predict_flight(
            vel,
            spin,
            BALL_DRAG_FACTOR,
            crate::game::ball::MAGNUS_FACTOR,
            Vec3::ZERO,
            &[],
        );
        assert_eq!((trace.landing, trace.hang_time), (landing, hang));
        assert_eq!(trace.hit, None);
        assert_eq!(
            classify_flight(&trace, &field),
            classify_contact(landing, &field)
        );
    }
}

#[test]
fn front_yard_fly_into_the_house_across_the_street_is_a_home_run() {
    let field = crate::game::variant::VariantId::FrontYard.field();
    // Straightaway, rising gently: sweep the speed until the flight first
    // reaches the house row across the street (z 40–48).
    // (Slower flights come down on the yard's picket fence first.)
    let trace = (20..80)
        .map(|s| yard_flight(s as f32 * 0.5, 15.0, 0.0))
        .find(|t| {
            t.hit
                .is_some_and(|h| field.zones[h.zone].name.starts_with("house"))
        })
        .expect("some speed reaches the houses");
    let hit = trace.hit.unwrap();
    let zone = &field.zones[hit.zone];
    assert!(
        zone.name.starts_with("house"),
        "first touch {:?}",
        zone.name
    );
    assert!(zone.solid);
    // A solid zone ends the predicted flight at the wall.
    assert!(
        (39.9..=48.1).contains(&trace.landing.z),
        "flight stops at the house: {:?}",
        trace.landing
    );
    assert_eq!(classify_flight(&trace, &field), ContactKind::HomeRun);
}

#[test]
fn front_yard_shot_between_houses_into_a_backyard_is_a_home_run() {
    let field = crate::game::variant::VariantId::FrontYard.field();
    // The gap between the houses at x = 0 and x = 22 is centred on x = 11
    // where the row stands (z = 44).
    let yaw = (11.0_f32 / 44.0).atan().to_degrees();
    let trace = yard_flight(40.0, 12.0, yaw);
    let hit = trace.hit.expect("reaches the backyards");
    assert_eq!(field.zones[hit.zone].name, "backyards", "{:?}", hit);
    assert!(!field.zones[hit.zone].solid);
    assert_eq!(classify_flight(&trace, &field), ContactKind::HomeRun);
}

#[test]
fn front_yard_short_fly_stays_live() {
    let field = crate::game::variant::VariantId::FrontYard.field();
    let trace = yard_flight(14.0, 30.0, 0.0);
    assert_eq!(trace.hit, None, "lands on the lawn: {:?}", trace.landing);
    assert_eq!(
        classify_flight(&trace, &field),
        ContactKind::Live { fair: true }
    );
}

#[test]
fn front_yard_house_in_foul_ground_is_not_a_home_run() {
    let mut field = crate::game::variant::VariantId::FrontYard.field();
    // Narrow fair ground so the house row's ends fall foul.
    field.fair_half_angle = 10.0_f32.to_radians();
    let hit_zone = field
        .zones
        .iter()
        .position(|z| z.name == "house 7 walls")
        .unwrap();
    let trace = FlightTrace {
        landing: Vec3::new(37.0, 0.0, 41.0),
        hang_time: 2.0,
        hit: Some(crate::game::park::ZoneHit {
            zone: hit_zone,
            pos: Vec3::new(37.0, 2.0, 41.0),
            time: 2.0,
        }),
    };
    assert_eq!(
        classify_flight(&trace, &field),
        ContactKind::Live { fair: false }
    );
}

#[test]
fn a_runner_on_third_reads_a_fly_from_the_bag() {
    // On third (one bag from home) a ball in the air means back to the bag.
    assert_eq!(read_depth(1, ContactClass::CatchableFly), 0.0);
    // On second he comes off, but not halfway; on first he goes halfway.
    let second = read_depth(2, ContactClass::CatchableFly);
    assert!(second > 0.0 && second < 0.5, "{second}");
    assert_eq!(read_depth(3, ContactClass::CatchableFly), 0.5);
    // A ground ball is read from halfway whatever the bag.
    assert_eq!(read_depth(1, ContactClass::Grounder), 0.5);
}
