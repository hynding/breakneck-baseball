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
//! - **Base running:** the running-game button sends the lead runner (with a
//!   banner), Manual holds him by default, and Auto ignores the buttons.

use crate::common;

use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use breakneck_baseball::game::animation::MoveIntent;
use breakneck_baseball::game::ball::Baseball;
use breakneck_baseball::game::fielding::ControlledFielder;
use breakneck_baseball::game::flow::{Phase, Play, PlayBanner, bat_arrival_z};
use breakneck_baseball::game::input::Intents;
use breakneck_baseball::game::player::Fielder;
use breakneck_baseball::game::rules::RunnerCall;
use breakneck_baseball::game::settings::{FieldingControl, RunningControl, Settings};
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
}

/// Live-ball frames seen this play.
#[derive(Resource, Default)]
struct LiveFrames(u32);

#[derive(Resource, Default)]
struct Banners(Vec<String>);

#[allow(clippy::too_many_arguments)]
fn drive(
    state: Res<State<GameState>>,
    thumbs: Res<Thumbs>,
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
            intents.get_mut(fielding).action = true;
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
    assert_eq!(
        manual.world().resource::<Play>().runner_orders().lead,
        RunnerCall::Hold,
        "Manual: nobody takes an extra base unless sent"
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
