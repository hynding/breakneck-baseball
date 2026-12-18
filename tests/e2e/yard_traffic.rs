//! End-to-end: a car on the Picket Fence Yard's street knocks a fielder
//! down. He is out of the play (`traffic::Knocked`), his rig is hidden and a
//! six-part ragdoll is thrown in his place; after the road's stun time he
//! is back up, the ragdoll is gone and the rig shows again.

use crate::common;

use bevy::prelude::*;

use breakneck_baseball::game::GameConfig;
use breakneck_baseball::game::player::Fielder;
use breakneck_baseball::game::ragdoll::RagdollPart;
use breakneck_baseball::game::traffic::{Car, Knocked};
use breakneck_baseball::game::variant::{FieldSpec, VariantId};

use common::{headless_app, start_game, tap_key};

#[test]
fn a_car_knocks_a_fielder_down_and_he_gets_back_up() {
    let mut app = headless_app();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_secs_f64(1.0 / 100.0),
    ));
    for _ in 0..4 {
        app.update();
    }
    tap_key(&mut app, KeyCode::KeyF);
    assert_eq!(
        app.world().resource::<GameConfig>().variant,
        VariantId::FrontYard
    );
    start_game(&mut app, KeyCode::Digit1);
    for _ in 0..30 {
        app.update();
    }
    let road = app
        .world()
        .resource::<FieldSpec>()
        .road
        .expect("the yard has a street");

    // The fielder standing nearest the street.
    let mut q = app
        .world_mut()
        .query_filtered::<(Entity, &Transform), With<Fielder>>();
    let (victim, at) = q
        .iter(app.world())
        .map(|(e, tf)| (e, tf.translation))
        .min_by(|a, b| (a.1.z - road.z).abs().total_cmp(&(b.1.z - road.z).abs()))
        .expect("fielders on the field");

    // A car right on top of him.
    app.world_mut().spawn((
        Car {
            dir: 1.0,
            speed: road.speed,
        },
        Transform::from_xyz(at.x - 1.0, 0.5, at.z),
    ));
    app.update();
    app.update();

    assert!(app.world().get::<Knocked>(victim).is_some(), "he is down");
    assert_eq!(
        app.world().get::<Visibility>(victim),
        Some(&Visibility::Hidden),
        "his rig is hidden"
    );
    let mut parts = app.world_mut().query::<&RagdollPart>();
    assert_eq!(
        parts
            .iter(app.world())
            .filter(|p| p.player == victim)
            .count(),
        6,
        "a six-part ragdoll stands in for him"
    );

    // Let the ragdoll fly and land, then wait out the stun.
    let frames = (road.stun_secs * 100.0) as u32 + 20;
    for _ in 0..frames {
        app.update();
    }
    assert!(
        app.world().get::<Knocked>(victim).is_none(),
        "he is back up"
    );
    assert_eq!(
        app.world().get::<Visibility>(victim),
        Some(&Visibility::Inherited),
        "his rig shows again"
    );
    let mut parts = app.world_mut().query::<&RagdollPart>();
    // (The same car may have gone on to bowl over the next fielder down
    // the street; only his own stand-in has to be gone.)
    assert_eq!(
        parts
            .iter(app.world())
            .filter(|p| p.player == victim)
            .count(),
        0,
        "his ragdoll is gone"
    );
}
