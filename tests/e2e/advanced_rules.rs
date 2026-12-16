//! End-to-end scenarios for the advanced rules, driven through the real app:
//! hit-by-pitch, stolen bases, caught stealing, infield force outs,
//! hit-and-run, and the dropped third strike. (The turned-two relay math
//! itself is pinned by the `resolve_thrown` unit tests in `rules.rs` —
//! `quick_force_at_second_turns_two` and friends; the live sim here proves
//! the force plays retire the side.)
//!
//! Each scenario is a staged script: the outer loop watches `Bases` /
//! `ScoreBoard` for the current milestone and bumps the `Stage` resource; the
//! in-app driver reads the stage and writes `Intents` (the CPU AI's seam).
//! Everything is deterministic — outcomes follow from pitch kind, aim, and
//! swing timing exactly as the unit-tested rules dictate.

use crate::common;

use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use breakneck_baseball::game::ball::Baseball;
use breakneck_baseball::game::flow::{Phase, Play, bat_arrival_z};
use breakneck_baseball::game::input::Intents;
use breakneck_baseball::game::roster::PlayerIdentity;
use breakneck_baseball::game::rules::Bases;
use breakneck_baseball::game::runner::Runner;
use breakneck_baseball::game::variant::Ruleset;
use breakneck_baseball::game::{GameState, ScoreBoard, Team};

use common::{DriveGame, headless_app, run_until, start_game};

/// Generous per-milestone budget (~60 sim-seconds — pitches wait out the
/// steal window, `Ruleset::steal_window_secs`, whenever runners are aboard).
const STAGE_FRAMES: u64 = 15_000;

#[derive(Resource, Default)]
struct Stage(usize);

fn start_two_player_game(app: &mut App) {
    app.init_resource::<Stage>();
    start_game(app, KeyCode::Digit2);
    // These staged scenarios script swings against the "classic" contact
    // windows (a squared-up swing = a base hit, etc.). The *shipped* Standard
    // windows are the B7 balance harness's to tune (`tests/balance_sim.rs` /
    // `variant.rs`); this test asserts *rule/flow* behaviour, not the balance
    // economy, so it pins the windows it depends on rather than inheriting the
    // tunable defaults — same decoupling as `e2e_cpu_timing`'s forced spread.
    let mut r = app.world_mut().resource_mut::<Ruleset>();
    r.batting.perfect_ms = 40.0;
    r.batting.solid_ms = 90.0;
    r.batting.foul_ms = 140.0;
    r.batting.exit_solid = 1.0;
    r.batting.exit_perfect = 1.25;
}

fn bases(app: &mut App) -> &Bases {
    app.world().resource::<Bases>()
}

fn score(app: &mut App) -> &ScoreBoard {
    app.world().resource::<ScoreBoard>()
}

/// The [`PlayerIdentity`] of whichever runner rig currently stands on `base`,
/// if any — used to pin who a walk/HBP runner actually is (see
/// `runner::sync_runners`'s doc comment on the walk/HBP identity race).
fn runner_identity(app: &mut App, base: usize) -> Option<PlayerIdentity> {
    let world = app.world_mut();
    let mut q = world.query::<(&Runner, &PlayerIdentity)>();
    q.iter(world)
        .find(|(r, _)| r.base == base)
        .map(|(_, id)| *id)
}

/// Advances the stage counter and runs until `milestone` holds.
fn expect_stage(app: &mut App, stage: usize, what: &str, milestone: impl FnMut(&mut App) -> bool) {
    app.world_mut().resource_mut::<Stage>().0 = stage;
    let reached = run_until(app, STAGE_FRAMES, milestone);
    let s = app.world().resource::<ScoreBoard>();
    assert!(
        reached.is_some(),
        "stage {stage} ({what}) never reached its milestone \
         (inning {} top={} outs={} balls={} strikes={})",
        s.inning,
        s.top_of_inning,
        s.outs,
        s.balls,
        s.strikes
    );
}

// ── Scenario 1: HBP → SB → CS → HBP → force outs → HBP → hit-and-run ─────────

/// Per-stage intents. The pitching side always initiates from PrePitch; the
/// batting side arms steals in the windup and times its swings off where the
/// bat will meet the live ball (`bat_arrival_z`).
fn drive_scenario(
    stage: Res<Stage>,
    state: Res<State<GameState>>,
    play: Option<Res<Play>>,
    score: Option<Res<ScoreBoard>>,
    mut intents: ResMut<Intents>,
    ball: Query<(&Transform, &Velocity), With<Baseball>>,
) {
    if *state.get() != GameState::Playing {
        return;
    }
    let (Some(play), Some(score)) = (play, score) else {
        return;
    };
    intents.home = default();
    intents.away = default();
    let fielding = score.fielding_team();
    let batting = score.batting_team();

    // (pitch aim, batter arms a steal?, batter swing window on the z where
    // the bat meets the ball)
    let (pitch_aim, arm_steal, swing) = match stage.0 {
        // Top of the 1st: Home pitches to Away.
        // S0: full-inside changeup plunks the batter.
        0 => (Vec2::new(-1.0, 0.0), false, None),
        // S1: centre changeup; runner sent — off-speed → stolen base.
        1 => (Vec2::ZERO, true, None),
        // S2: high fastball; runner sent — caught stealing.
        2 => (Vec2::new(0.0, 0.6), true, None),
        // S3: plunk the next batter to restock first base.
        3 => (Vec2::new(-1.0, 0.0), false, None),
        // S4: centre changeup, batter tops late grounders sprayed at the
        // first baseman with a runner on first → force plays until the
        // side is retired. (With the pre-pitch steal window the defense is
        // fully set every pitch, so a tap in front of the plate — where no
        // set fielder stands — is an infield single, not a force.)
        4 => (Vec2::ZERO, false, Some((-0.6, -0.35, Vec2::new(0.9, -1.0)))),
        // Bottom of the 1st: Away pitches to Home.
        // S5: plunk the Home batter.
        5 => (Vec2::new(-1.0, 0.0), false, None),
        // S6: hit-and-run — runner goes, batter slaps a low single;
        // the jump sends him first-to-third. Contact is timed dead on the
        // plate (Perfect, zero pull yaw) so the exit multiplier lands a
        // centred single, not extra bases.
        6 => (Vec2::ZERO, true, Some((-0.1, 0.05, Vec2::new(0.0, -1.0)))),
        _ => (Vec2::ZERO, false, None),
    };

    match play.phase {
        Phase::PrePitch => {
            let intent = intents.get_mut(fielding);
            intent.aim = pitch_aim;
            intent.action = true;
        }
        Phase::WindUp if arm_steal => {
            intents.get_mut(batting).aim = Vec2::new(0.0, -1.0);
        }
        Phase::Pitch => {
            if let (Some((z_min, z_max, aim)), Ok((t, v))) = (swing, ball.single()) {
                let intent = intents.get_mut(batting);
                intent.aim = aim;
                let z = bat_arrival_z(t.translation.z, v.linvel.z);
                if z >= z_min && z <= z_max {
                    intent.action = true;
                }
            }
        }
        _ => {}
    }
}

#[test]
fn hbp_steals_force_outs_and_hit_and_run() {
    let mut app = headless_app();
    app.add_systems(DriveGame, drive_scenario);
    start_two_player_game(&mut app);
    // The script below was tuned against the old leadoff hitter (STONE,
    // lineup index 0, who now bats ninth): pin him so the steal has the
    // same runner.
    common::put_slot_at_the_plate(&mut app, 9);

    expect_stage(&mut app, 0, "hit-by-pitch", |app| bases(app).is_occupied(0));
    // The runner on first must wear the identity of the batter who was just
    // hit — STONE (lineup index 0, pinned above), the top of the 1st's
    // very first
    // batter — not the next hitter the batting order has already advanced
    // to by the time this frame's identity re-stamp runs. A dropped
    // `.after(sync_runners)` ordering constraint (see runner.rs/jersey.rs)
    // would make this scheduler-dependent instead of pinned.
    assert_eq!(
        runner_identity(&mut app, 0),
        Some(PlayerIdentity {
            team: Team::Away,
            index: 0
        }),
        "the HBP runner on first must be the batter who was hit, not the next hitter"
    );
    expect_stage(&mut app, 1, "stolen base", |app| {
        let b = bases(app);
        b.is_occupied(1) && !b.is_occupied(0)
    });
    expect_stage(&mut app, 2, "caught stealing", |app| {
        let no_runners = !(0..3).any(|i| bases(app).is_occupied(i));
        no_runners && score(app).outs == 1
    });
    // The count survived the caught stealing: two pitches were taken (the
    // centre changeup and the high fastball) and neither reset the at-bat.
    let s = score(&mut app);
    assert_eq!(
        s.balls + s.strikes,
        2,
        "the batter's count must carry through a caught stealing \
         (balls={} strikes={})",
        s.balls,
        s.strikes
    );

    expect_stage(&mut app, 3, "second hit-by-pitch", |app| {
        bases(app).is_occupied(0) && score(app).outs == 1
    });
    expect_stage(&mut app, 4, "force outs retire the side", |app| {
        !score(app).top_of_inning
    });
    let s = score(&mut app);
    assert_eq!(s.inning, 1, "the forces end the half, not the game");
    assert_eq!(s.outs, 0, "outs reset after the flip");
    assert_eq!((s.home_runs, s.away_runs), (0, 0));

    expect_stage(&mut app, 5, "hit-by-pitch on the Home batter", |app| {
        bases(app).is_occupied(0)
    });
    expect_stage(&mut app, 6, "hit-and-run first-to-third", |app| {
        let b = bases(app);
        b.is_occupied(0) && b.is_occupied(2)
    });
    let b = bases(&mut app);
    assert!(
        !b.is_occupied(1),
        "the hit-and-run jump must clear second (runner went first-to-third)"
    );
}

// ── Scenario 2: dropped third strike ─────────────────────────────────────────

/// The pitcher spins curveballs; the batter flails at each one while it is
/// far out of reach — the bat comes through with the ball still five metres
/// out (a swinging strike). Strike three on a curve with first base open
/// gets away — the batter reaches.
fn drive_whiffs(
    state: Res<State<GameState>>,
    play: Option<Res<Play>>,
    score: Option<Res<ScoreBoard>>,
    mut intents: ResMut<Intents>,
    ball: Query<(&Transform, &Velocity), With<Baseball>>,
) {
    if *state.get() != GameState::Playing {
        return;
    }
    let (Some(play), Some(score)) = (play, score) else {
        return;
    };
    intents.home = default();
    intents.away = default();
    match play.phase {
        Phase::PrePitch => {
            let intent = intents.get_mut(score.fielding_team());
            intent.aim = Vec2::new(0.0, -1.0); // curveball
            intent.action = true;
        }
        Phase::Pitch => {
            if let Ok((t, v)) = ball.single()
                && bat_arrival_z(t.translation.z, v.linvel.z) > 5.0
            {
                intents.get_mut(score.batting_team()).action = true;
            }
        }
        _ => {}
    }
}

#[test]
fn dropped_third_strike_lets_the_batter_reach() {
    let mut app = headless_app();
    app.add_systems(DriveGame, drive_whiffs);
    start_two_player_game(&mut app);

    let reached = run_until(&mut app, STAGE_FRAMES, |app| bases(app).is_occupied(0));
    let s = score(&mut app);
    assert!(
        reached.is_some(),
        "the batter never reached on the dropped third \
         (outs={} balls={} strikes={})",
        s.outs,
        s.balls,
        s.strikes
    );
    assert_eq!(s.outs, 0, "a dropped third strike is not an out");
    assert_eq!(
        (s.balls, s.strikes),
        (0, 0),
        "the next batter starts with a fresh count"
    );
}
