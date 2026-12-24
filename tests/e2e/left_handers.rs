//! End-to-end: left-handers on the field (docs/BASEBALL.md, "Batting side",
//! "Pitching hand"). The away starter throws left: his rig is mirrored on
//! the mound. A left-handed batter stands in the first-base box, mirrored;
//! a switch-hitter bats right against the lefty.

use crate::common;

use bevy::prelude::*;

use breakneck_baseball::game::flow::{Phase, Play};
use breakneck_baseball::game::input::{Controllers, InputSource};
use breakneck_baseball::game::player::{BATTER_STAND_X, Batter, Pitcher};
use breakneck_baseball::game::roster::{AtBat, Bats, OnMound, Throws};

use breakneck_baseball::game::scenario::{self, Scenario};

use common::{headless_app, run_until, start_game};

fn root_x(app: &mut App, scale: bool, batter: bool) -> f32 {
    let world = app.world_mut();
    let tf = if batter {
        *world
            .query_filtered::<&Transform, With<Batter>>()
            .single(world)
            .unwrap()
    } else {
        *world
            .query_filtered::<&Transform, With<Pitcher>>()
            .single(world)
            .unwrap()
    };
    if scale { tf.scale.x } else { tf.translation.x }
}

/// Sets up the bottom of the first with batting-order `slot` at the plate
/// at the next dead ball, and lets the batter step in.
fn bottom_of_the_first(app: &mut App, slot: u32) {
    let dead = run_until(app, 20_000, |app| {
        app.world().resource::<Play>().phase == Phase::PrePitch
    });
    assert!(dead.is_some(), "never reached a dead ball");
    scenario::apply_to_world(
        app.world_mut(),
        &Scenario {
            inning: 1,
            top: false,
            batter_slot: Some(slot),
            ..Default::default()
        },
    )
    .expect("ball is dead at PrePitch");
    settle(app);
}

/// Lets the batter set up at a fresh PrePitch: a few frames for the side
/// to sync and the rig to step in.
fn settle(app: &mut App) {
    for _ in 0..5 {
        app.update();
    }
}

#[test]
fn the_left_handed_starter_and_the_lefty_and_switch_hitters_take_their_sides() {
    let mut app = headless_app();
    start_game(&mut app, KeyCode::Digit1);
    *app.world_mut().resource_mut::<Controllers>() = Controllers {
        home: InputSource::Cpu,
        away: InputSource::Cpu,
        ..Controllers::default()
    };
    // The bottom of the first: the away starter (a lefty) on the mound.
    // Slot 5 is the switch-hitter: against the lefty he bats right.
    bottom_of_the_first(&mut app, 5);
    assert_eq!(app.world().resource::<OnMound>().0, Throws::Left);
    assert_eq!(app.world().resource::<AtBat>().0, Bats::Right);
    assert_eq!(
        root_x(&mut app, true, false),
        -1.0,
        "the lefty's rig is mirrored"
    );
    assert_eq!(root_x(&mut app, true, true), 1.0);
    assert!((root_x(&mut app, false, true) - BATTER_STAND_X).abs() < 0.05);

    // Slot 2 bats left: the first-base box, mirrored.
    bottom_of_the_first(&mut app, 2);
    assert_eq!(app.world().resource::<AtBat>().0, Bats::Left);
    assert_eq!(root_x(&mut app, true, true), -1.0);
    assert!((root_x(&mut app, false, true) + BATTER_STAND_X).abs() < 0.05);
}
