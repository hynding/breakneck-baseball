//! End-to-end: live base runners, the play a game gets when either side has
//! FIELDING or BASE RUNNING on Manual. Scripted players swing and pitch; the
//! fielders, the runners and the umpires do the rest, for many plays, and
//! every one of them has to end sensibly.

use crate::common;

use bevy::prelude::*;

use breakneck_baseball::game::ScoreBoard;
use breakneck_baseball::game::coach::CoachReport;
use breakneck_baseball::game::flow::{Phase, Play, PlayBanner};
use breakneck_baseball::game::rules::{Bases, Fate};
use breakneck_baseball::game::runner::Runner;
use breakneck_baseball::game::settings::{BattingStyle, FieldingControl, RunningControl, Settings};

use common::{MatrixMode, headless_app, start_matrix_game};

#[derive(Resource, Default)]
struct Banners(Vec<String>);

fn log_banners(mut banners: MessageReader<PlayBanner>, mut log: ResMut<Banners>) {
    log.0.extend(banners.read().map(|b| b.text.clone()));
}

fn now(app: &App) -> f32 {
    app.world().resource::<Time>().elapsed_secs()
}

fn occupied(app: &App) -> Vec<usize> {
    let bases = app.world().resource::<Bases>();
    (0..bases.count())
        .filter(|&b| bases.is_occupied(b))
        .collect()
}

/// Plays until `plays` live runs have been called, checking each.
fn soak(mode: MatrixMode, fielding: FieldingControl, running: RunningControl, plays: u32) {
    let mut app = headless_app();
    app.init_resource::<Banners>()
        .add_systems(Last, log_banners);
    {
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.fielding = fielding;
        settings.running = running;
    }
    start_matrix_game(&mut app, mode, BattingStyle::ClassicTiming, "balanced");
    let mut done = 0;
    let mut began: Option<f32> = None;
    for _ in 0..400_000 {
        app.update();
        let play = app.world().resource::<Play>();
        let (phase, live) = (play.phase, play.live_run().is_some());
        match (phase, began) {
            (Phase::InPlay, None) if live => {
                began = Some(now(&app));
                app.world_mut().resource_mut::<Banners>().0.clear();
            }
            (Phase::InPlay, Some(_)) => {
                if let Some(run) = app.world().resource::<Play>().live_run() {
                    // Nobody passes the man ahead of him.
                    let on: Vec<f32> = run
                        .runners
                        .iter()
                        .filter(|r| r.fate == Fate::Running)
                        .map(|r| r.at)
                        .collect();
                    assert!(on.windows(2).all(|w| w[0] > w[1]), "{on:?}");
                }
            }
            (Phase::InPlay, None) => {}
            (Phase::Result, Some(at)) if live => {
                began = None;
                let secs = now(&app) - at;
                done += 1;
                let play = app.world().resource::<Play>();
                let call = play.last_outcome();
                let on = occupied(&app);
                println!(
                    "{secs:5.1}s {call:?} on {on:?} outs {} {:?}",
                    app.world().resource::<ScoreBoard>().outs,
                    app.world().resource::<Banners>().0,
                );
                assert!(secs < 24.0, "that play never ended by itself");
                // The rigs on the bases are the runners on the bases.
                for _ in 0..5 {
                    app.update();
                }
                let mut rigs: Vec<usize> = {
                    let mut q = app.world_mut().query::<&Runner>();
                    q.iter(app.world()).map(|r| r.base).collect()
                };
                rigs.sort_unstable();
                assert_eq!(rigs, on, "rigs and bases disagree");
                if done >= plays {
                    break;
                }
            }
            (_, Some(_)) => began = None, // a foul
            _ => {}
        }
    }
    assert!(done >= plays, "only {done} live plays");
    let report = app.world().resource::<CoachReport>();
    let violations: Vec<_> = report.violations().collect();
    assert!(violations.is_empty(), "Coach violations:\n{violations:#?}");
}

#[test]
fn a_manual_offense_against_the_cpu() {
    soak(
        MatrixMode::OnePlayerVsCpu,
        FieldingControl::Assisted,
        RunningControl::Manual,
        6,
    );
}

#[test]
fn the_defense_plays_itself_against_manual_runners() {
    soak(
        MatrixMode::TwoPlayers,
        FieldingControl::Auto,
        RunningControl::Manual,
        6,
    );
}

#[test]
fn a_manual_defense_left_alone_still_ends_every_play() {
    soak(
        MatrixMode::TwoPlayers,
        FieldingControl::Manual,
        RunningControl::Assisted,
        4,
    );
}
