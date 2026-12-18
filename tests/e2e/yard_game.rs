//! End-to-end: whole CPU-vs-CPU games in the Picket Fence Yard. The yard is
//! a park file (`src/game/core/parks/front_yard.ron`) with its own rules —
//! peg-outs, a scoring post, four a side, the pitcher on the sidewalk — so
//! this plays it through to GAME OVER and tallies what happened: a stalled
//! play, a pitch stuck on the picket fence or a runner who never scores
//! would never finish. The tallies print (`--nocapture`) as the yard's
//! economy read; the asserts are the loose sanity band.

use crate::common;

use bevy::prelude::*;

use breakneck_baseball::game::flow::PlayBanner;
use breakneck_baseball::game::input::{Controllers, InputSource};
use breakneck_baseball::game::rules::BattingOrder;
use breakneck_baseball::game::variant::VariantId;
use breakneck_baseball::game::{GameConfig, GameState, ScoreBoard};

use common::{DriveGame, HeadlessConfig, headless_app_with, run_until, start_game, tap_key};

const MAX_FRAMES: u64 = 400_000;

#[derive(Resource, Default, Debug)]
struct YardTally {
    pegged: u32,
    home_runs: u32,
    strikeouts: u32,
    hits: u32,
    banners: u32,
}

fn tally(mut banners: MessageReader<PlayBanner>, mut t: ResMut<YardTally>) {
    for b in banners.read() {
        let s = b.text.as_str();
        t.banners += 1;
        if s.starts_with("PEGGED") {
            t.pegged += 1;
        } else if s.starts_with("HOME RUN") {
            t.home_runs += 1;
        } else if s == "STRIKEOUT!" {
            t.strikeouts += 1;
        } else if s.starts_with("SINGLE") || s.starts_with("DOUBLE ") || s.starts_with("TRIPLE") {
            t.hits += 1;
        }
    }
}

fn play_yard_game(offset_frames: u32) -> (YardTally, u32, u32) {
    // Single-threaded without skeletal sampling, as the balance sim plays.
    let mut app = headless_app_with(HeadlessConfig {
        single_threaded: true,
        skip_skeletal_sampling: true,
        ..Default::default()
    });
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_secs_f64(1.0 / 100.0),
    ));
    app.init_resource::<YardTally>();
    app.add_systems(DriveGame, tally);
    for _ in 0..4 + offset_frames {
        app.update();
    }
    tap_key(&mut app, KeyCode::KeyF);
    assert_eq!(
        app.world().resource::<GameConfig>().variant,
        VariantId::FrontYard
    );
    start_game(&mut app, KeyCode::Digit1);
    *app.world_mut().resource_mut::<Controllers>() = Controllers {
        home: InputSource::Cpu,
        away: InputSource::Cpu,
        ..Controllers::default()
    };
    assert_eq!(app.world().resource::<BattingOrder>().size(), 4);
    let over = run_until(&mut app, MAX_FRAMES, |app| {
        *app.world().resource::<State<GameState>>().get() == GameState::GameOver
    });
    let s = app.world().resource::<ScoreBoard>();
    assert!(
        over.is_some(),
        "the yard game never ended (inning {} top={} outs={} H={} A={})",
        s.inning,
        s.top_of_inning,
        s.outs,
        s.home_runs,
        s.away_runs
    );
    let (home, away) = (s.home_runs, s.away_runs);
    let t = app.world_mut().remove_resource::<YardTally>().unwrap();
    (t, home, away)
}

#[test]
fn cpu_yard_games_play_to_the_end() {
    let mut total = YardTally::default();
    let mut runs = 0;
    const GAMES: u32 = 2;
    for g in 0..GAMES {
        let (t, home, away) = play_yard_game(g * 37);
        println!("yard game {g}: {home}-{away} {t:?}");
        runs += home + away;
        total.pegged += t.pegged;
        total.home_runs += t.home_runs;
        total.strikeouts += t.strikeouts;
        total.hits += t.hits;
        total.banners += t.banners;
    }
    println!("yard total over {GAMES} games: {runs} runs, {total:?}");
    // Loose sanity: three innings a side means at least 18 outs each game,
    // and a yard game should see the ball put in play.
    assert!(total.banners >= 18 * GAMES, "{total:?}");
    assert!(total.hits + total.pegged + total.home_runs > 0, "{total:?}");
}
