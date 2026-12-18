//! End-to-end: the park's zones are physical. The front yard's houses are
//! zones (`game::park`) that call home runs, and each solid zone spawns a
//! collider (`present::field` `spawn_zone_colliders`) so the live ball
//! caroms off the same box the rules trace against. These rays, cast
//! through Rapier's own query pipeline in a running front-yard game, pin
//! that the colliders are where the zones say.

use crate::common;

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy_rapier3d::prelude::{QueryFilter, ReadRapierContext};

use breakneck_baseball::game::GameConfig;
use breakneck_baseball::game::variant::{FieldSpec, VariantId};

use common::{headless_app, start_game, tap_key};

/// Distance to the first collider along a ray, if any within `max`.
fn ray(app: &mut App, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
    app.world_mut()
        .run_system_once(move |ctx: ReadRapierContext| {
            let ctx = ctx.single().expect("one rapier context");
            ctx.cast_ray(origin, dir, max, true, QueryFilter::only_fixed())
                .map(|(_, toi)| toi)
        })
        .expect("ray system runs")
}

fn front_yard_game() -> App {
    let mut app = headless_app();
    for _ in 0..4 {
        app.update();
    }
    tap_key(&mut app, KeyCode::KeyF);
    assert_eq!(
        app.world().resource::<GameConfig>().variant,
        VariantId::FrontYard
    );
    start_game(&mut app, KeyCode::Digit1);
    // A few physics steps so the new colliders reach the query pipeline.
    for _ in 0..10 {
        app.update();
    }
    assert!(!app.world().resource::<FieldSpec>().zones.is_empty());
    app
}

#[test]
fn the_ball_hits_the_houses_the_zones_call_home_runs() {
    let mut app = front_yard_game();
    // Straight out at head height: the middle house's front wall (7 m deep,
    // centred on z 44) is at z 40.5.
    let toi = ray(&mut app, Vec3::new(0.0, 3.0, 30.0), Vec3::Z, 30.0)
        .expect("the house across the street is solid");
    assert!((toi - 10.5).abs() < 0.05, "front wall at z={}", 30.0 + toi);
    // Dropping onto that house: the roof slab's top is at 6.8 m.
    let toi =
        ray(&mut app, Vec3::new(0.0, 20.0, 44.0), Vec3::NEG_Y, 30.0).expect("the roof is solid");
    assert!((toi - 13.2).abs() < 0.05, "roof top at y={}", 20.0 - toi);
    // Through the gap between two houses (x 7.5..14.5): nothing to hit
    // until the backyards, which are an area, not a wall.
    assert_eq!(
        ray(&mut app, Vec3::new(11.0, 3.0, 30.0), Vec3::Z, 60.0),
        None,
        "the gap between houses is open"
    );
}

#[test]
fn the_picket_fence_and_its_posts_stop_the_ball_too() {
    let mut app = front_yard_game();
    // Knee-high across the yard toward the far fence (z 13).
    let toi =
        ray(&mut app, Vec3::new(-4.0, 0.5, 5.0), Vec3::Z, 20.0).expect("the far fence is solid");
    assert!((toi - 7.94).abs() < 0.05, "fence face at z={}", 5.0 + toi);
    // Over the fence's 1 m top, nothing until the street.
    assert_eq!(
        ray(&mut app, Vec3::new(-4.0, 1.2, 5.0), Vec3::Z, 20.0),
        None,
        "a liner clears the pickets"
    );
    // The home post, at head height above the pickets.
    let toi = ray(&mut app, Vec3::new(3.0, 1.2, 3.0), Vec3::NEG_Z, 10.0)
        .expect("the home post stands above the fence");
    assert!((toi - 3.92).abs() < 0.05, "post face at z={}", 3.0 - toi);
}

#[test]
fn a_four_player_yard_bats_four() {
    use breakneck_baseball::game::rules::BattingOrder;
    let app = front_yard_game();
    let order = app.world().resource::<BattingOrder>();
    assert_eq!(order.size(), 4, "pitcher + three fielders a side");
}
