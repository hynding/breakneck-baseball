//! Every person on the field spawns as a glTF SceneRoot rig whose skeleton
//! instantiates headless (AnimationPlayer present under each root).

use crate::common;

use bevy::animation::AnimationPlayer;
use bevy::input::keyboard::KeyCode;
use bevy::prelude::*;
use breakneck_baseball::game::player::GltfRig;

#[test]
fn rigs_spawn_gltf_scenes_headless() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);

    // 1 pitcher + 9 fielders + batter + umpires all use the glTF model.
    let roots = app
        .world_mut()
        .query_filtered::<Entity, With<GltfRig>>()
        .iter(app.world())
        .count();
    assert!(roots >= 11, "expected all people as glTF rigs, got {roots}");

    // Scenes instantiate async — run until every root grew a skeleton.
    let wired = common::run_until(&mut app, 4_000, |app| {
        let players = app
            .world_mut()
            .query::<&AnimationPlayer>()
            .iter(app.world())
            .count();
        players >= roots
    });
    assert!(wired.is_some(), "glTF scenes never instantiated skeletons");
}

use breakneck_baseball::game::model_assets::{RigBones, RigPlayer};

#[test]
fn rigs_wire_graph_and_bones() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);
    let wired = common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let total = world
            .query_filtered::<(), With<GltfRig>>()
            .iter(world)
            .count();
        let done = world
            .query_filtered::<(), (With<GltfRig>, With<RigPlayer>, With<RigBones>)>()
            .iter(world)
            .count();
        total > 0 && done == total
    });
    assert!(
        wired.is_some(),
        "some glTF rigs never wired (skeleton or named bones missing)"
    );
}

use breakneck_baseball::game::animation::{AnimClip, stance_clip};
use breakneck_baseball::game::player::CatcherRole;
use breakneck_baseball::game::roster::{PlayerIdentity, Rosters};

#[test]
fn catcher_crouch_reaches_the_graph() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);
    // The duel starts immediately; catcher_crouch inserts CatcherCrouch,
    // and the driver must forward it to the skeleton's AnimationPlayer.
    let animated = common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        world
            .query_filtered::<&RigPlayer, With<CatcherRole>>()
            .iter(world)
            .any(|rig| rig.current == Some(AnimClip::CatcherCrouch))
    });
    assert!(
        animated.is_some(),
        "driver never started CatcherCrouch on the catcher's skeleton"
    );
}

use breakneck_baseball::game::jersey::JerseyQuad;
use breakneck_baseball::game::model_assets::GltfJerseyMesh;

#[test]
fn gltf_rigs_recolor_and_mount_jerseys() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);
    common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let total = world
            .query_filtered::<(), With<GltfRig>>()
            .iter(world)
            .count();
        let done = world
            .query_filtered::<(), (With<GltfRig>, With<RigPlayer>)>()
            .iter(world)
            .count();
        total > 0 && done == total
    })
    .expect("rigs wired");

    // Recolour reached the skinned meshes: at least one jersey mesh exists,
    // and defense vs batter wear different material handles.
    let world = app.world_mut();
    let mut mats = std::collections::HashMap::new();
    let mut q = world.query::<(&GltfJerseyMesh, &MeshMaterial3d<StandardMaterial>)>();
    for (tag, mat) in q.iter(world) {
        // RigUnit gains a Debug derive in this task so it can key the map.
        mats.entry(format!("{:?}", tag.unit))
            .or_insert_with(Vec::new)
            .push(mat.0.clone());
    }
    assert!(
        mats.len() >= 2,
        "expected defense and batter jersey meshes, got {mats:?}"
    );

    // Jersey lettering rides bones now: every quad's parent is a named bone.
    let mut parents = world.query::<(&JerseyQuad, &ChildOf)>();
    let mut names = world.query::<&Name>();
    let quad_parents: Vec<Entity> = parents.iter(world).map(|(_, p)| p.parent()).collect();
    assert!(!quad_parents.is_empty());
    for parent in quad_parents {
        let name = names
            .get(world, parent)
            .expect("quad parent must be a named bone");
        assert!(
            matches!(name.as_str(), "Spine" | "UpperArm.L" | "UpperArm.R"),
            "quad mounted on {name} — expected a contract bone"
        );
    }
}

use breakneck_baseball::game::model_assets::GltfPart;
use breakneck_baseball::game::player::RigUnit;
use breakneck_baseball::game::theme::ThemeId;

/// Regression for the bug where `GltfTeamMaterials` was baked once against
/// whatever theme happened to be active the instant the Gltf finished
/// loading, and never re-tinted afterwards — cycling themes on the menu
/// left glTF rigs permanently in Daylight Classic's colours. Cycle to
/// Midnight Neon on the menu *before* starting, then assert the fielding
/// team's baked jersey material actually carries Midnight Neon's colour,
/// not Daylight Classic's.
#[test]
fn gltf_team_tints_follow_a_theme_cycled_before_kickoff() {
    let mut app = common::headless_app();
    common::tap_key(&mut app, KeyCode::KeyT); // Daylight Classic -> Midnight Neon
    common::start_game(&mut app, KeyCode::Digit2);
    common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let total = world
            .query_filtered::<(), With<GltfRig>>()
            .iter(world)
            .count();
        let done = world
            .query_filtered::<(), (With<GltfRig>, With<RigPlayer>)>()
            .iter(world)
            .count();
        total > 0 && done == total
    })
    .expect("rigs wired");

    let world = app.world_mut();
    // Top of the 1st: Away bats, Home fields — the tagged Defense jersey
    // mesh wears the fielding (Home) team's colour.
    let mut q = world.query::<(&GltfJerseyMesh, &MeshMaterial3d<StandardMaterial>)>();
    let defense_handle = q
        .iter(world)
        .find(|(tag, _)| tag.unit == RigUnit::Defense && tag.part == GltfPart::Jersey)
        .map(|(_, mat)| mat.0.clone())
        .expect("a defense jersey mesh must be tagged");

    let materials = world.resource::<Assets<StandardMaterial>>();
    let actual = materials
        .get(&defense_handle)
        .expect("tagged material must be loaded")
        .base_color;

    let daylight_home_jersey = ThemeId::DaylightClassic.build().home.jersey;
    let midnight_home_jersey = ThemeId::MidnightNeon.build().home.jersey;
    assert_eq!(
        actual, midnight_home_jersey,
        "defense jersey material still shows the boot-time theme, not the active one"
    );
    assert_ne!(
        actual, daylight_home_jersey,
        "defense jersey material never left Daylight Classic's colour"
    );
}

use breakneck_baseball::game::model_assets::RigAnimations;
use breakneck_baseball::game::player::Batter;

/// The bat is skinned into the shared mesh, so every glTF rig instantiates a
/// bat-material submesh — catchers, fielders, umpires, and run-out rigs
/// (`RigUnit::Batter` but no `Batter` marker) all carry one. Only the plate
/// batter (the `Batter`-marked rig) should ever show it.
#[test]
fn bat_shows_only_on_the_batter() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);
    common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let total = world
            .query_filtered::<(), With<GltfRig>>()
            .iter(world)
            .count();
        let done = world
            .query_filtered::<(), (With<GltfRig>, With<RigPlayer>)>()
            .iter(world)
            .count();
        total > 0 && done == total
    })
    .expect("rigs wired");

    let world = app.world_mut();
    let bat_material = world.resource::<RigAnimations>().bat_material.clone();

    let mut roots = world.query_filtered::<(Entity, Option<&Batter>), With<GltfRig>>();
    let roots: Vec<(Entity, bool)> = roots
        .iter(world)
        .map(|(e, batter)| (e, batter.is_some()))
        .collect();
    assert!(!roots.is_empty(), "expected wired glTF rigs to exist");

    let mut children_q = world.query::<&Children>();
    let mut mats_q = world.query::<&MeshMaterial3d<StandardMaterial>>();

    for (root, is_batter) in roots {
        let mut bat_meshes = Vec::new();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if let Ok(mat) = mats_q.get(world, e)
                && mat.0 == bat_material
            {
                bat_meshes.push(e);
            }
            if let Ok(children) = children_q.get(world, e) {
                stack.extend(children.iter());
            }
        }
        assert_eq!(
            bat_meshes.len(),
            1,
            "rig {root:?} (batter={is_batter}) expected exactly one bat submesh, got {bat_meshes:?}"
        );
        let bat_mesh = bat_meshes[0];
        let visibility = world
            .get::<Visibility>(bat_mesh)
            .expect("bat submesh must have a Visibility component");
        if is_batter {
            assert_eq!(
                *visibility,
                Visibility::Inherited,
                "batter's bat submesh must be visible"
            );
        } else {
            assert_eq!(
                *visibility,
                Visibility::Hidden,
                "non-batter rig {root:?}'s bat submesh must be hidden"
            );
        }
    }
}

/// The shoulder numbers lie flat on the outside of each sleeve, facing
/// away from the body. They used to hang on the arm bone's centre line,
/// edge-on and 9 cm behind it, so on the rebuilt model each one stuck out
/// of the back of the sleeve like a number coming unstitched (play test
/// 2026-12-19). Checked in the posed world, against each quad's own arm
/// bone, so it holds whatever the arm is doing: the patch sits about one
/// sleeve radius off the bone's axis, its face points straight out from
/// that axis, and it faces away from the player's body.
#[test]
fn shoulder_numbers_lie_on_the_outside_of_the_sleeves() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);
    common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let total = world
            .query_filtered::<(), With<GltfRig>>()
            .iter(world)
            .count();
        let done = world
            .query_filtered::<(), (With<GltfRig>, With<RigPlayer>)>()
            .iter(world)
            .count();
        total > 0 && done == total
    })
    .expect("rigs wired");
    // Let the re-parent land and transforms propagate.
    for _ in 0..5 {
        app.update();
    }

    let world = app.world_mut();
    let mut quads = world.query::<(&JerseyQuad, &GlobalTransform, &ChildOf)>();
    let entries: Vec<(Entity, GlobalTransform, Entity)> = quads
        .iter(world)
        .map(|(quad, gt, parent)| (quad.rig(), *gt, parent.parent()))
        .collect();
    let mut names = world.query::<(&Name, &GlobalTransform)>();
    let mut roots = world.query::<&GlobalTransform>();
    let mut checked = 0;
    for (rig, quad, parent) in entries {
        let Ok((name, bone)) = names.get(world, parent) else {
            continue;
        };
        if !matches!(name.as_str(), "UpperArm.L" | "UpperArm.R") {
            continue;
        }
        let name = name.as_str().to_owned();
        let bone = *bone;
        let root = roots.get(world, rig).expect("rig root").translation();
        let axis = bone.rotation() * Vec3::Y;
        let v = quad.translation() - bone.translation();
        let radial = v - axis * v.dot(axis);
        let normal = quad.rotation() * Vec3::Z;
        assert!(
            (0.06..0.085).contains(&radial.length()),
            "{name} number sits {:.3} m off the arm's axis, not on the sleeve",
            radial.length()
        );
        assert!(
            normal.dot(radial.normalize()) > 0.95,
            "{name} number does not face out of the sleeve (normal {normal:?}, out {radial:?})"
        );
        let away = Vec3::new(
            quad.translation().x - root.x,
            0.0,
            quad.translation().z - root.z,
        );
        assert!(normal.dot(away) > 0.0, "{name} number faces into the body");
        checked += 1;
    }
    assert!(
        checked >= 2,
        "expected shoulder quads on the arms, checked {checked}"
    );
}

use breakneck_baseball::game::ScoreBoard;
use breakneck_baseball::game::input::Intents;
use common::DriveGame;

/// Task 18: the plate batter holds his batting stance loop through the duel
/// — mirrors `catcher_crouch_reaches_the_graph` on the batting side of the
/// plate — and pressing swing replaces it with `BatterSwing` (never
/// `SwingBat`/`RecoverSwing`: those alias `BatterSwing` via `node_for`, so
/// the batter's own `RigPlayer` never shows them). Phase 3 makes the stance
/// personal: the away leadoff (STONE, batting first in the top 1st) has
/// `stance: UprightClosed` in `data/players.ron`, so his hold resolves to
/// `StanceClosed`, not the shared `BattingStance` — see
/// `animation::stance_clip`.
#[test]
fn batting_stance_then_swing_reach_the_graph() {
    let mut app = common::headless_app();
    common::start_game(&mut app, KeyCode::Digit2);

    // The duel starts immediately; batter_stance inserts the leadoff
    // hitter's personal stance clip, and the driver must forward it to the
    // batter's skeleton.
    let stanced = common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        let rosters = world.resource::<Rosters>().clone();
        world
            .query_filtered::<(&RigPlayer, &PlayerIdentity), With<Batter>>()
            .iter(world)
            .any(|(rig, id)| {
                let stance = rosters.team(id.team).card(id.index).appearance.style.stance;
                rig.current == Some(stance_clip(stance))
            })
    });
    assert!(
        stanced.is_some(),
        "driver never started the batter's personal stance clip on his skeleton"
    );

    // Press swing for the batting side every frame from here on (mirrors
    // the DriveGame pattern the other e2e suites use to inject Intents
    // after PreUpdate's keyboard clear) until the graph shows BatterSwing.
    fn press_swing(mut intents: ResMut<Intents>, score: Res<ScoreBoard>) {
        intents.get_mut(score.batting_team()).action = true;
    }
    app.add_systems(DriveGame, press_swing);

    let swung = common::run_until(&mut app, 4_000, |app| {
        let world = app.world_mut();
        world
            .query_filtered::<&RigPlayer, With<Batter>>()
            .iter(world)
            .any(|rig| rig.current == Some(AnimClip::BatterSwing))
    });
    assert!(
        swung.is_some(),
        "swing press never replaced the held stance with BatterSwing on the batter's skeleton"
    );
}
