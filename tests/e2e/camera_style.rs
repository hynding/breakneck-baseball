//! End-to-end: the Standard camera style (the default; `settings::CameraStyle`).
//! A lone human who is pitching sees the pitch from behind the pitcher with
//! their left/right mirrored to match the screen; two humans share the
//! batting view; and a ball in play is held on one tracking camera behind
//! home from the cut off the plate to the call, never the cinematic
//! ground-ball, fielder, runner or base cams.

use crate::common;

use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use breakneck_baseball::game::GameState;
use breakneck_baseball::game::ScoreBoard;
use breakneck_baseball::game::ball::Baseball;
use breakneck_baseball::game::camera::{BroadcastRig, DuelView, DuelViewChoice, MainCamera, Shot};
use breakneck_baseball::game::flow::{Phase, Play, bat_arrival_z};
use breakneck_baseball::game::input::{AimMirror, Intents};
use breakneck_baseball::game::settings::{CameraStyle, Settings};

use common::{DT, DriveGame, headless_app, run_until, start_game, tap_key};

const MAX_FRAMES: u64 = 20_000;

/// The low single up the middle `base_cam.rs` scripts: a centre changeup
/// topped late, a grounder a set fielder gathers and throws.
fn drive(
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
            intent.aim = Vec2::ZERO;
            intent.action = true;
        }
        Phase::Pitch => {
            if let Ok((t, v)) = ball.single()
                && (-0.1..=0.05).contains(&bat_arrival_z(t.translation.z, v.linvel.z))
            {
                let intent = intents.get_mut(score.batting_team());
                intent.aim = Vec2::new(0.0, -1.0);
                intent.action = true;
            }
        }
        _ => {}
    }
}

fn shot(app: &App) -> Option<Shot> {
    app.world().resource::<BroadcastRig>().shot()
}

fn phase(app: &App) -> Phase {
    app.world().resource::<Play>().phase
}

fn duel_ready(app: &mut App) -> bool {
    let play = app.world().resource::<Play>();
    play.phase == Phase::PrePitch
        && !play.walkup_active()
        && matches!(shot(app), Some(Shot::Duel(_)))
}

#[test]
fn standard_is_the_default_and_tracks_a_grounder_to_the_call() {
    let mut app = headless_app();
    assert_eq!(
        app.world().resource::<Settings>().camera_style,
        CameraStyle::Standard
    );
    app.add_systems(DriveGame, drive);
    start_game(&mut app, KeyCode::Digit2);

    let contact = run_until(&mut app, MAX_FRAMES, |app| phase(app) == Phase::InPlay);
    assert!(contact.is_some(), "never put the ball in play");
    let cut = run_until(&mut app, (0.5 / DT) as u64, |app| {
        !matches!(shot(app), Some(Shot::Duel(_)))
    });
    assert!(cut.is_some(), "never cut away from the plate after contact");
    assert_eq!(shot(&app), Some(Shot::Tracking));

    // From the cut to the next pitch: only the tracking shot (and, once the
    // plate appearance is over, the walk-up and duel), the lens always
    // behind the plate looking out.
    let mut called = false;
    let done = run_until(&mut app, MAX_FRAMES, |app| {
        called |= phase(app) == Phase::Result;
        let s = shot(app);
        if matches!(phase(app), Phase::InPlay | Phase::Result) && s != Some(Shot::Tracking) {
            panic!("Standard cut to {s:?} in {:?}", phase(app));
        }
        if s == Some(Shot::Tracking) {
            let cam = app
                .world_mut()
                .query_filtered::<&Transform, With<MainCamera>>()
                .single(app.world())
                .unwrap();
            assert!(
                cam.translation.z < 0.0,
                "the eye left home: {}",
                cam.translation
            );
            assert!(
                cam.forward().z > 0.0,
                "the lens turned away from the field: {:?}",
                cam.forward()
            );
        }
        phase(app) == Phase::PrePitch
    });
    assert!(done.is_some(), "the play never ended");
    assert!(called, "the play was never called");
}

#[test]
fn a_lone_human_pitching_sees_it_from_the_mound_with_mirrored_aim() {
    let mut app = headless_app();
    // One player: the human is Home, so the top of the first is theirs to
    // pitch.
    start_game(&mut app, KeyCode::Digit1);
    let ready = run_until(&mut app, MAX_FRAMES, duel_ready);
    assert!(ready.is_some(), "never reached the first pitch's duel");
    assert!(app.world().resource::<ScoreBoard>().top_of_inning);
    assert_eq!(*app.world().resource::<DuelView>(), DuelView::BehindPitcher);
    assert_eq!(shot(&app), Some(Shot::Duel(DuelView::BehindPitcher)));
    assert_eq!(*app.world().resource::<AimMirror>(), AimMirror(true));

    // V cycles the pitching pick only; the batting pick is untouched.
    tap_key(&mut app, KeyCode::KeyV);
    app.update();
    assert_eq!(
        *app.world().resource::<DuelView>(),
        DuelView::BroadcastPlate
    );
    let choice = *app.world().resource::<DuelViewChoice>();
    assert_eq!(choice.pitching, DuelView::BroadcastPlate);
    assert_eq!(choice.batting, DuelView::BattingZoom);
    assert_eq!(
        *app.world().resource::<AimMirror>(),
        AimMirror(false),
        "only the view from the mound mirrors"
    );

    // Cinematic shows everyone the batting pick.
    app.world_mut().resource_mut::<Settings>().camera_style = CameraStyle::Cinematic;
    app.update();
    app.update();
    assert_eq!(*app.world().resource::<DuelView>(), DuelView::BattingZoom);
    assert_eq!(*app.world().resource::<AimMirror>(), AimMirror(false));
}

#[test]
fn two_players_share_the_batting_view() {
    let mut app = headless_app();
    start_game(&mut app, KeyCode::Digit2);
    let ready = run_until(&mut app, MAX_FRAMES, duel_ready);
    assert!(ready.is_some(), "never reached the first pitch's duel");
    assert_eq!(*app.world().resource::<DuelView>(), DuelView::BattingZoom);
    assert_eq!(*app.world().resource::<AimMirror>(), AimMirror(false));
}
