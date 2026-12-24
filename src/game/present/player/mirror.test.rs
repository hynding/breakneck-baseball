//! Unit tests for [`super`] — the mirrored (left-handed) batter.

use super::*;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, mirror_batter);
    app
}

#[test]
fn a_mirrored_batter_wears_cull_free_copies_and_gets_his_own_back() {
    let mut app = app();
    let original = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    let batter = app
        .world_mut()
        .spawn((Batter, Transform::from_scale(Vec3::new(-1.0, 1.0, 1.0))))
        .id();
    let part = app
        .world_mut()
        .spawn((MeshMaterial3d(original.clone()), ChildOf(batter)))
        .id();

    app.update();
    let worn = app
        .world()
        .get::<MeshMaterial3d<StandardMaterial>>(part)
        .unwrap()
        .0
        .clone();
    assert_ne!(worn, original, "the mirrored rig gets a copy");
    let mats = app.world().resource::<Assets<StandardMaterial>>();
    assert_eq!(mats.get(&worn).unwrap().cull_mode, None);
    assert!(
        mats.get(&original).unwrap().cull_mode.is_some(),
        "the shared original is untouched"
    );

    // Another update reuses the same copy rather than minting more.
    app.update();
    assert_eq!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(part)
            .unwrap()
            .0,
        worn
    );

    // A right-hander steps in: the original comes back.
    app.world_mut()
        .get_mut::<Transform>(batter)
        .unwrap()
        .scale
        .x = 1.0;
    app.update();
    assert_eq!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(part)
            .unwrap()
            .0,
        original
    );
}
