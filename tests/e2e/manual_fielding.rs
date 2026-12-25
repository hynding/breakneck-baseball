//! End-to-end: the FIELDING and BASE RUNNING settings (Auto / Assisted /
//! Manual) on a real live ball.
//!
//! Two scripted humans (no CPU): the defense pitches a straight changeup,
//! the offense meets it dead-on the plate, and the ball goes live with a
//! human on each side. Then:
//!
//! - **Manual fielding:** the chaser is the controlled fielder (the ring sits
//!   at his feet), he stands while the stick is centred, and the switch
//!   button (the manager's call) hands the ball to a team mate.
//! - **Auto fielding:** nobody is under human control and the stick steers
//!   nobody.
//! - **Playing the ball by hand:** a dive reaches a ball going by, a manual
//!   holder keeps it until he throws (hard, or wild when held too long),
//!   steps on the bag for the force, or hits the cutoff man.
//! - **Base running:** the running-game button sends the lead runner (with a
//!   banner), Manual holds him by default, and Auto ignores the buttons.

use crate::common;

use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use breakneck_baseball::game::animation::{AnimClip, MoveIntent, Playing};
use breakneck_baseball::game::ball::Baseball;
use breakneck_baseball::game::fielding::ControlledFielder;
use breakneck_baseball::game::flow::{LiveBallEvent, Phase, Play, PlayBanner, bat_arrival_z};
use breakneck_baseball::game::input::{Intents, TeamIntent};
use breakneck_baseball::game::player::Fielder;
use breakneck_baseball::game::rules::{Fate, LiveOut, LiveRun, Outcome, RunnerCall};
use breakneck_baseball::game::scenario::{Scenario, apply_to_world};
use breakneck_baseball::game::settings::{FieldingControl, RunningControl, Settings};
use breakneck_baseball::game::variant::VariantId;
use breakneck_baseball::game::{GameState, ScoreBoard};

use common::{DriveGame, headless_app, run_until, start_game};

const BUDGET: u64 = 20_000;

/// What the scripted thumbs do once the ball is live.
#[derive(Resource, Default, Clone, Copy)]
struct Thumbs {
    /// Defense: press the switch button on this live-ball frame.
    switch_at: Option<u32>,
    /// Defense: hold the stick here for the whole live ball.
    steer: Vec2,
    /// Offense: press the running-game button on this live-ball frame.
    send_at: Option<u32>,
    /// Offense: press it once the defense has an out.
    send_after_an_out: bool,
    /// Defense: no pitch yet.
    hold_the_pitch: bool,
    /// Defense: exactly this for one live-ball frame.
    once: Option<TeamIntent>,
    /// Defense: exactly this until it is taken away.
    held: Option<TeamIntent>,
}

/// Live-ball frames seen this play.
#[derive(Resource, Default)]
struct LiveFrames(u32);

/// Every throw the defense made.
#[derive(Resource, Default)]
struct Throws(Vec<(usize, f32, bool)>);

fn log_throws(mut events: MessageReader<LiveBallEvent>, mut log: ResMut<Throws>) {
    for event in events.read() {
        if let LiveBallEvent::Thrown {
            base, arm, wild, ..
        } = *event
        {
            log.0.push((base, arm, wild));
        }
    }
}

#[derive(Resource, Default)]
struct Banners(Vec<String>);

#[allow(clippy::too_many_arguments)]
fn drive(
    state: Res<State<GameState>>,
    mut thumbs: ResMut<Thumbs>,
    play: Option<Res<Play>>,
    score: Option<Res<ScoreBoard>>,
    mut frames: ResMut<LiveFrames>,
    mut intents: ResMut<Intents>,
    mut banners: MessageReader<PlayBanner>,
    mut log: ResMut<Banners>,
    ball: Query<(&Transform, &Velocity), With<Baseball>>,
) {
    log.0.extend(banners.read().map(|b| b.text.clone()));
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
    match play.phase {
        Phase::PrePitch => {
            frames.0 = 0;
            intents.get_mut(fielding).action = !thumbs.hold_the_pitch;
        }
        Phase::Pitch => {
            if let Ok((t, v)) = ball.single() {
                let z = bat_arrival_z(t.translation.z, v.linvel.z);
                if (-0.3..=0.3).contains(&z) {
                    intents.get_mut(batting).action = true;
                }
            }
        }
        Phase::InPlay => {
            frames.0 += 1;
            let defense = intents.get_mut(fielding);
            defense.aim = thumbs.steer;
            defense.tactic = thumbs.switch_at == Some(frames.0);
            if let Some(exactly) = thumbs.held {
                *defense = exactly;
            }
            if let Some(exactly) = thumbs.once.take() {
                *defense = exactly;
            }
            intents.get_mut(batting).secondary = thumbs.send_at == Some(frames.0);
        }
        _ => {}
    }
}

fn app_with(fielding: FieldingControl, running: RunningControl, thumbs: Thumbs) -> App {
    let mut app = headless_app();
    {
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.fielding = fielding;
        settings.running = running;
    }
    app.insert_resource(thumbs)
        .init_resource::<LiveFrames>()
        .init_resource::<Banners>()
        .init_resource::<Throws>()
        .add_systems(Last, log_throws)
        .add_systems(DriveGame, drive);
    start_game(&mut app, KeyCode::Digit2);
    app
}

/// Steps to the first live ball that a fielder chases (not a home run).
fn to_live_ball(app: &mut App) {
    let live = run_until(app, BUDGET, |app| {
        let play = app.world().resource::<Play>();
        play.phase == Phase::InPlay && !play.is_resolved()
    });
    assert!(live.is_some(), "never reached a live ball");
}

fn controlled(app: &App) -> Option<Entity> {
    app.world().resource::<ControlledFielder>().0
}

#[test]
fn manual_fielding_controls_the_chaser_and_switches() {
    let mut app = app_with(
        FieldingControl::Manual,
        RunningControl::Assisted,
        Thumbs {
            switch_at: Some(12),
            ..default()
        },
    );
    to_live_ball(&mut app);
    // A few frames in: the chaser is ours, and with the stick centred he
    // stands where he is instead of running the auto route.
    let first = run_until(&mut app, 10, |app| controlled(app).is_some());
    assert!(first.is_some(), "manual fielding must control the chaser");
    let chaser = controlled(&app).unwrap();
    assert!(
        app.world().get::<Fielder>(chaser).is_some(),
        "the controlled man is a fielder"
    );
    app.update();
    let intent = app.world().get::<MoveIntent>(chaser).unwrap();
    assert_eq!(
        intent.target, None,
        "a manual fielder with the stick centred has no auto route"
    );

    // The switch press hands the ball to someone else.
    run_until(&mut app, 30, |app| {
        app.world().resource::<LiveFrames>().0 >= 13
    });
    let after = controlled(&app);
    assert!(
        after.is_some() && after != Some(chaser),
        "the switch button must hand the chase to a team mate (was {chaser:?}, now {after:?})"
    );
}

#[test]
fn auto_fielding_controls_nobody() {
    let mut app = app_with(
        FieldingControl::Auto,
        RunningControl::Assisted,
        Thumbs {
            switch_at: Some(5),
            steer: Vec2::new(1.0, 0.0),
            ..default()
        },
    );
    to_live_ball(&mut app);
    let mut seen = 0;
    run_until(&mut app, 40, |app| {
        assert_eq!(controlled(app), None, "Auto fielding controls nobody");
        seen += 1;
        app.world().resource::<Play>().phase != Phase::InPlay
    });
    assert!(
        seen > 10,
        "the live ball ended too soon to tell ({seen} frames)"
    );
}

#[test]
fn assisted_fielding_controls_the_chaser() {
    let mut app = app_with(
        FieldingControl::Assisted,
        RunningControl::Assisted,
        Thumbs::default(),
    );
    to_live_ball(&mut app);
    let first = run_until(&mut app, 10, |app| controlled(app).is_some());
    assert!(first.is_some(), "the default keeps the human on the chaser");
}

#[test]
fn running_game_button_sends_the_lead_runner() {
    let mut app = app_with(
        FieldingControl::Assisted,
        RunningControl::Assisted,
        Thumbs {
            send_at: Some(3),
            ..default()
        },
    );
    to_live_ball(&mut app);
    assert_eq!(
        app.world().resource::<Play>().runner_orders().lead,
        RunnerCall::Neutral,
        "Assisted leaves the lead runner to his read until a press"
    );
    run_until(&mut app, 10, |app| {
        app.world().resource::<LiveFrames>().0 >= 4
    });
    assert_eq!(
        app.world().resource::<Play>().runner_orders().lead,
        RunnerCall::Send
    );
    assert!(
        app.world()
            .resource::<Banners>()
            .0
            .iter()
            .any(|b| b == "RUNNER SENT"),
        "the send is confirmed with a banner"
    );
}

#[test]
fn manual_running_holds_until_sent_and_auto_ignores_the_buttons() {
    let mut manual = app_with(
        FieldingControl::Assisted,
        RunningControl::Manual,
        Thumbs::default(),
    );
    to_live_ball(&mut manual);
    manual.update();
    assert!(
        manual.world().resource::<Play>().live_run().is_some(),
        "Manual: the runners are the player's, live"
    );

    let mut auto = app_with(
        FieldingControl::Assisted,
        RunningControl::Auto,
        Thumbs {
            send_at: Some(2),
            ..default()
        },
    );
    to_live_ball(&mut auto);
    run_until(&mut auto, 10, |app| {
        app.world().resource::<LiveFrames>().0 >= 4
    });
    assert_eq!(
        auto.world().resource::<Play>().runner_orders().lead,
        RunnerCall::Neutral,
        "Auto: the buttons call nothing"
    );
    assert!(
        !auto
            .world()
            .resource::<Banners>()
            .0
            .iter()
            .any(|b| b == "RUNNER SENT")
    );
}

/// Puts the live ball at `pos` moving at `vel`.
fn place_ball(app: &mut App, pos: Vec3, vel: Vec3) {
    let mut q = app
        .world_mut()
        .query_filtered::<(&mut Transform, &mut Velocity), With<Baseball>>();
    let (mut tf, mut v) = q.single_mut(app.world_mut()).unwrap();
    tf.translation = pos;
    v.linvel = vel;
    v.angvel = Vec3::ZERO;
}

fn ball_at(app: &mut App) -> Vec3 {
    let mut q = app
        .world_mut()
        .query_filtered::<&Transform, With<Baseball>>();
    q.single(app.world()).unwrap().translation
}

fn where_is(app: &App, man: Entity) -> Vec3 {
    app.world().get::<Transform>(man).unwrap().translation
}

/// A manual defense whose controlled fielder, moved to `at`, has just
/// gathered the ball.
fn manual_holder(at: Vec3) -> (App, Entity) {
    let mut app = app_with(
        FieldingControl::Manual,
        RunningControl::Auto,
        Thumbs::default(),
    );
    to_live_ball(&mut app);
    run_until(&mut app, 10, |app| controlled(app).is_some());
    let man = controlled(&app).unwrap();
    let y = where_is(&app, man).y;
    app.world_mut()
        .get_mut::<Transform>(man)
        .unwrap()
        .translation = Vec3::new(at.x, y, at.z);
    // The bounce, out of his reach (a ball at his feet would be a catch)…
    place_ball(&mut app, Vec3::new(at.x, 0.1, at.z + 6.0), Vec3::NEG_Y);
    app.update();
    // …then the scoop.
    for _ in 0..20 {
        place_ball(&mut app, Vec3::new(at.x, 0.1, at.z), Vec3::NEG_Y * 0.1);
        app.update();
        if ball_at(&mut app).y > 0.4 {
            break;
        }
    }
    assert!(ball_at(&mut app).y > 0.4, "he never picked the ball up");
    (app, man)
}

fn press(aim: Vec2) -> TeamIntent {
    TeamIntent {
        aim,
        action: true,
        action_held: true,
        ..default()
    }
}

/// Presses action aiming at `aim`, holds it for `secs`, and lets go.
fn wind_up_and_throw(app: &mut App, aim: Vec2, secs: f32) {
    let start = app.world().resource::<Time>().elapsed_secs();
    let hold = TeamIntent {
        action: false,
        ..press(aim)
    };
    {
        let mut thumbs = app.world_mut().resource_mut::<Thumbs>();
        thumbs.once = Some(press(aim));
        thumbs.held = Some(hold);
    }
    run_until(app, 500, |app| {
        app.world().resource::<Time>().elapsed_secs() >= start + secs
    });
    app.world_mut().resource_mut::<Thumbs>().held = None;
    app.update();
    app.update();
}

fn throws(app: &App) -> &[(usize, f32, bool)] {
    &app.world().resource::<Throws>().0
}

#[test]
fn a_dive_gets_a_ball_going_by() {
    let mut app = app_with(
        FieldingControl::Manual,
        RunningControl::Auto,
        Thumbs::default(),
    );
    to_live_ball(&mut app);
    run_until(&mut app, 10, |app| controlled(app).is_some());
    let man = controlled(&app).unwrap();
    let him = where_is(&app, man);
    // On the ground first, then going by 2.5 m to his side.
    place_ball(
        &mut app,
        Vec3::new(him.x + 2.5, 0.1, him.z - 8.0),
        Vec3::NEG_Y,
    );
    app.update();
    place_ball(
        &mut app,
        Vec3::new(him.x + 2.5, 0.1, him.z - 3.0),
        Vec3::Z * 14.0,
    );
    app.world_mut().resource_mut::<Thumbs>().once = Some(press(Vec2::ZERO));
    app.update();
    app.update();
    assert_eq!(
        app.world().get::<Playing>(man).map(|p| p.clip),
        Some(AnimClip::Dive)
    );
    let got_it = run_until(&mut app, 60, |app| {
        let him = where_is(app, man);
        let ball = ball_at(app);
        ball.y > 0.4 && Vec2::new(ball.x - him.x, ball.z - him.z).length() < 0.1
    });
    assert!(
        got_it.is_some(),
        "the dive missed it: ball {:?}, him {:?} from {him:?}, {:?}",
        ball_at(&mut app),
        where_is(&app, man),
        app.world().resource::<Play>().last_outcome()
    );
    assert!(
        where_is(&app, man).x > him.x + 0.4,
        "he slid toward the ball"
    );
}

#[test]
fn a_manual_holder_keeps_the_ball_and_runs_with_it() {
    let (mut app, man) = manual_holder(Vec3::new(8.0, 0.0, 36.0));
    let from = where_is(&app, man);
    app.world_mut().resource_mut::<Thumbs>().held = Some(TeamIntent {
        aim: Vec2::Y,
        ..default()
    });
    let start = app.world().resource::<Time>().elapsed_secs();
    run_until(&mut app, 500, |app| {
        app.world().resource::<Time>().elapsed_secs() > start + 1.2
    });
    assert!(throws(&app).is_empty(), "nobody throws it for him");
    assert!(where_is(&app, man).z > from.z + 4.0, "he runs with it");
    assert_eq!(controlled(&app), Some(man));
}

#[test]
fn a_quick_release_throws_and_a_held_one_throws_harder() {
    let at = Vec3::new(8.0, 0.0, 36.0);
    let (mut app, _) = manual_holder(at);
    // Screen right is first base.
    wind_up_and_throw(&mut app, Vec2::X, 0.05);
    let [(base, soft, wild)] = *throws(&app) else {
        panic!("one throw, got {:?}", throws(&app));
    };
    assert_eq!((base, wild), (0, false));

    let (mut app, _) = manual_holder(at);
    wind_up_and_throw(&mut app, Vec2::X, 0.42);
    let [(base, hard, wild)] = *throws(&app) else {
        panic!("one throw, got {:?}", throws(&app));
    };
    assert_eq!((base, wild), (0, false));
    assert!(hard > soft * 1.2, "{hard} vs {soft}");
}

#[test]
fn a_throw_held_too_long_gets_away() {
    let (mut app, _) = manual_holder(Vec3::new(8.0, 0.0, 36.0));
    wind_up_and_throw(&mut app, Vec2::X, 0.75);
    assert!(matches!(throws(&app), [(0, _, true)]), "{:?}", throws(&app));
    // It is loose now, and nobody chases it for him: the batter is safe.
    let safe = run_until(&mut app, 6_000, |app| {
        let play = app.world().resource::<Play>();
        let run = play.live_run().expect("a manual defense plays it live");
        assert!(run.error);
        run.runners.last().is_some_and(|batter| batter.touched >= 1)
    });
    assert!(safe.is_some(), "nobody is out on a throw that got away");
}

#[test]
fn stepping_on_first_beats_the_batter() {
    let first = VariantId::Standard.field().base_positions[0];
    let (mut app, _) = manual_holder(first + Vec3::new(0.3, 0.0, 0.0));
    let called = run_until(&mut app, 3_000, |app| {
        app.world().resource::<Play>().phase != Phase::InPlay
    });
    assert!(called.is_some());
    let call = app.world().resource::<Play>().last_outcome();
    assert!(matches!(call, Some(Outcome::Out(_))), "{call:?}");
}

#[test]
fn the_switch_button_hits_the_cutoff_man() {
    let (mut app, man) = manual_holder(Vec3::new(12.0, 0.0, 92.0));
    app.world_mut().resource_mut::<Thumbs>().once = Some(TeamIntent {
        tactic: true,
        ..default()
    });
    app.update();
    app.update();
    let cutoff = controlled(&app).expect("the cutoff man is ours now");
    assert_ne!(cutoff, man);
    assert!(where_is(&app, cutoff).z < 85.0, "nearer home");
    let has_it = run_until(&mut app, 3_000, |app| {
        let him = where_is(app, cutoff);
        let ball = ball_at(app);
        Vec2::new(ball.x - him.x, ball.z - him.z).length() < 0.05 && ball.y > 0.4
    });
    assert!(
        has_it.is_some(),
        "the throw never got to him: ball {:?}, him {:?}, {:?}",
        ball_at(&mut app),
        where_is(&app, cutoff),
        app.world().resource::<Play>().phase
    );
    assert!(throws(&app).is_empty(), "a relay is not the play's throw");
}

/// A live play with `bases` occupied and the ball on the ground in front of
/// the man chasing it, who is at `at`. Nobody touches the defense's stick, so
/// it plays the ball itself. Returns the finished run.
fn on_the_ground(bases: [bool; 3], at: Vec3, thumbs: Thumbs) -> LiveRun {
    let mut app = app_with(
        FieldingControl::Assisted,
        RunningControl::Manual,
        Thumbs {
            hold_the_pitch: true,
            ..thumbs
        },
    );
    let set = Scenario {
        bases: bases.to_vec(),
        ..default()
    };
    apply_to_world(app.world_mut(), &set).expect("the ball is dead");
    // (The men on base get there first.)
    let start = app.world().resource::<Time>().elapsed_secs();
    run_until(&mut app, 3_000, |app| {
        app.world().resource::<Time>().elapsed_secs() > start + 5.0
    });
    app.world_mut().resource_mut::<Thumbs>().hold_the_pitch = false;
    to_live_ball(&mut app);
    run_until(&mut app, 10, |app| controlled(app).is_some());
    let man = controlled(&app).unwrap();
    let y = where_is(&app, man).y;
    app.world_mut()
        .get_mut::<Transform>(man)
        .unwrap()
        .translation = Vec3::new(at.x, y, at.z);
    place_ball(&mut app, Vec3::new(at.x, 0.1, at.z - 4.0), Vec3::NEG_Y);
    app.update();
    place_ball(&mut app, Vec3::new(at.x, 0.1, at.z - 4.0), Vec3::Z * 9.0);
    let start = app.world().resource::<Time>().elapsed_secs();
    let mut sent = false;
    let over = run_until(&mut app, 12_000, |app| {
        let out = app
            .world()
            .resource::<Play>()
            .live_run()
            .is_some_and(|run| run.runners.iter().any(|r| r.fate == Fate::Out));
        if thumbs.send_after_an_out && out && !sent {
            sent = true;
            let next = app.world().resource::<LiveFrames>().0 + 1;
            app.world_mut().resource_mut::<Thumbs>().send_at = Some(next);
        }
        app.world().resource::<Play>().phase == Phase::Result
    });
    assert!(over.is_some(), "the play never ended");
    let secs = app.world().resource::<Time>().elapsed_secs() - start;
    let run = app.world().resource::<Play>().live_run().unwrap().clone();
    println!(
        "{secs:.1}s {:?} {:?}",
        run.result(),
        app.world().resource::<Banners>().0
    );
    assert!(secs < 20.0, "{secs} s");
    run
}

#[test]
fn a_grounder_with_a_man_on_first_is_two() {
    let short = Vec3::new(9.0, 0.0, 36.0);
    let result = on_the_ground([true, false, false], short, Thumbs::default());
    let result = result.result();
    assert!(result.outs >= 1, "{result:?}");
    assert!(matches!(result.runner_out, Some((2, LiveOut::Force))));
}

#[test]
fn a_runner_sent_into_the_ball_is_tagged() {
    // They get the batter at first, and only then is the man on second told
    // to go: the ball is across the infield long before he is.
    let run = on_the_ground(
        [false, true, false],
        Vec3::new(9.0, 0.0, 36.0),
        Thumbs {
            send_after_an_out: true,
            ..default()
        },
    );
    let result = run.result();
    assert_eq!(result.batter_out, Some(LiveOut::Force), "{result:?}");
    assert!(
        matches!(result.runner_out, Some((3, LiveOut::Tag))),
        "{result:?}"
    );
}

#[test]
fn a_runner_sent_on_a_ball_to_the_deep_makes_it() {
    let run = on_the_ground(
        [false, true, false],
        Vec3::new(35.0, 0.0, 95.0),
        Thumbs {
            send_at: Some(4),
            ..default()
        },
    );
    let result = run.result();
    assert_eq!(result.outs, 0, "{result:?}");
    assert!(result.bases[2].is_some() || result.runs == 1, "{result:?}");
}
