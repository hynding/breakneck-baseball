//! The title screen: the live park behind the menu, the camera's lap of it,
//! and the "PRESS START" card the app boots to.
//!
//! The backdrop is a full game scene built while the menu is up, so the
//! contract that matters is that a game cannot tell it was there: leaving
//! the menu tears it down before the game spawns its own, and the camera
//! is back in its spawn pose for the game's first frame.

use crate::common;

use bevy::prelude::*;

use breakneck_baseball::game::camera::MainCamera;
use breakneck_baseball::game::field::{MenuBackdrop, PitchersMound, REBUILD_SETTLE_SECS};
use breakneck_baseball::game::menu::TitleSplash;
use breakneck_baseball::game::variant::{FieldSpec, VariantId};
use breakneck_baseball::game::{GameConfig, GameState};
use common::{headless_app, run_until, start_game, tap_key};

fn mounds(app: &mut App) -> usize {
    let world = app.world_mut();
    world
        .query_filtered::<(), With<PitchersMound>>()
        .iter(world)
        .count()
}

fn lights(app: &mut App) -> usize {
    let world = app.world_mut();
    world.query::<&DirectionalLight>().iter(world).count()
}

fn camera(app: &mut App) -> Transform {
    let world = app.world_mut();
    *world
        .query_filtered::<&Transform, With<MainCamera>>()
        .single(world)
        .expect("one main camera")
}

/// The camera's spawn pose, recorded before any `Update` frame moves it.
#[derive(Resource, Default)]
struct SpawnPose(Option<Transform>);

fn record_spawn_pose(camera: Query<&Transform, With<MainCamera>>, mut pose: ResMut<SpawnPose>) {
    pose.0 = camera.single().ok().copied();
}

/// Boots a harness that records the spawn pose; returns it after boot.
fn boot(app: &mut App) -> Transform {
    app.init_resource::<SpawnPose>()
        .add_systems(PostStartup, record_spawn_pose);
    for _ in 0..4 {
        app.update();
    }
    app.world()
        .resource::<SpawnPose>()
        .0
        .expect("the camera spawned")
}

fn state(app: &App) -> GameState {
    app.world().resource::<State<GameState>>().get().clone()
}

#[test]
fn the_menu_stands_over_the_park_and_the_game_gets_its_own() {
    let mut app = headless_app();
    let spawn_pose = boot(&mut app);
    assert_eq!(state(&app), GameState::MainMenu);
    assert!(
        app.world().resource::<MenuBackdrop>().is_built(),
        "the menu builds the park behind it"
    );
    assert_eq!(mounds(&mut app), 1, "one park behind the menu");
    assert_eq!(lights(&mut app), 1, "the park is lit");
    let lap = camera(&mut app);
    assert!(
        lap.translation.distance(spawn_pose.translation) > 1.0,
        "the camera flies its lap while the menu is up"
    );

    start_game(&mut app, KeyCode::Digit1);
    assert_eq!(
        mounds(&mut app),
        1,
        "the backdrop went before the game's park"
    );
    assert_eq!(lights(&mut app), 1, "one sun, not two");
}

/// The camera as the game's first frame inherits it.
#[derive(Resource, Default)]
struct OpeningPose(Option<Transform>);

fn record_opening_pose(camera: Query<&Transform, With<MainCamera>>, mut pose: ResMut<OpeningPose>) {
    pose.0 = camera.single().ok().copied();
}

#[test]
fn the_camera_is_back_in_its_spawn_pose_when_a_game_starts() {
    let mut app = headless_app();
    // `OnEnter(Playing)` runs after the menu's `OnExit` and before any
    // `Update` camera work: exactly what the game is handed.
    app.init_resource::<OpeningPose>()
        .add_systems(OnEnter(GameState::Playing), record_opening_pose);
    let spawn_pose = boot(&mut app);
    start_game(&mut app, KeyCode::Digit1);
    let opening = app
        .world()
        .resource::<OpeningPose>()
        .0
        .expect("the game started");
    assert!(
        opening.translation.distance(spawn_pose.translation) < 1e-3
            && opening.rotation.angle_between(spawn_pose.rotation) < 1e-3,
        "the game opened from {opening:?}, not the spawn pose {spawn_pose:?}"
    );
}

#[test]
fn cycling_the_field_rebuilds_the_backdrop_once_it_settles() {
    let mut app = headless_app();
    for _ in 0..4 {
        app.update();
    }
    let builds = app.world().resource::<MenuBackdrop>().builds;
    // Two quick presses: Standard -> Front Yard -> Standard would be
    // pointless to build twice; one press and a wait builds once.
    tap_key(&mut app, KeyCode::KeyF);
    assert_eq!(
        app.world().resource::<GameConfig>().variant,
        VariantId::FrontYard
    );
    let rebuilt = run_until(&mut app, 600, |app| {
        app.world().resource::<MenuBackdrop>().builds > builds
    });
    assert!(rebuilt.is_some(), "the backdrop never caught up with F");
    assert_eq!(
        app.world().resource::<MenuBackdrop>().builds,
        builds + 1,
        "one rebuild per settled choice"
    );
    assert_eq!(
        app.world().resource::<FieldSpec>().scenery,
        VariantId::FrontYard.field().scenery,
        "the backdrop is the park the menu picked"
    );
    assert_eq!(mounds(&mut app), 1, "the old park went");
    // The settle wait is real time; it is short.
    const { assert!(REBUILD_SETTLE_SECS < 1.0) };
}

#[test]
fn the_title_card_gives_way_to_the_menu_on_any_press() {
    let mut app = headless_app();
    app.insert_resource(TitleSplash::shown());
    for _ in 0..4 {
        app.update();
    }
    let cursor_text = |app: &mut App| {
        let world = app.world_mut();
        world
            .query::<&Text>()
            .iter(world)
            .map(|t| t.0.clone())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let card = cursor_text(&mut app);
    assert!(
        card.contains("PRESS"),
        "the title card shows its prompt:\n{card}"
    );
    assert!(!card.contains("Field"), "the menu waits behind it:\n{card}");

    // Down would move the cursor on the menu; on the card it only clears
    // the card.
    tap_key(&mut app, KeyCode::ArrowDown);
    assert!(!app.world().resource::<TitleSplash>().up);
    assert_eq!(state(&app), GameState::MainMenu);
    let menu = cursor_text(&mut app);
    assert!(
        menu.contains("> 1   One Player"),
        "the clearing press must not move the cursor:\n{menu}"
    );
}

#[test]
fn the_launch_keys_start_a_game_straight_from_the_title_card() {
    let mut app = headless_app();
    app.insert_resource(TitleSplash::shown());
    for _ in 0..4 {
        app.update();
    }
    start_game(&mut app, KeyCode::Digit1);
    assert_eq!(state(&app), GameState::Playing);
}
