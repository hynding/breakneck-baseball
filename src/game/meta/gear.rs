//! Per-player visual dressing beyond jerseys: skin tones, headwear, and
//! gear props. Everything here is driven by [`PlayerIdentity`] →
//! [`PlayerAppearance`]; the systems only mutate materials, visibility,
//! and prop children — never rules, never `ScoreBoard`.

use std::collections::HashMap;
use std::mem::take;

use bevy::prelude::*;

use crate::game::Team;
use crate::game::appearance::{Arms, Eyewear, Headwear, PlayerAppearance, SkinTone};
use crate::game::model_assets::{
    GltfTeamMaterials, RigAnimations, RigBones, RigCapMeshes, RigSkinMeshes,
};
use crate::game::roster::{PlayerIdentity, Rosters};

/// Lazy cache of tinted skin materials, one per swatch — bounded by the
/// palette, not the roster (the `JerseyCache` precedent).
#[derive(Resource, Default)]
pub struct SkinMaterials(HashMap<SkinTone, Handle<StandardMaterial>>);

impl SkinMaterials {
    fn get(
        &mut self,
        tone: SkinTone,
        base: &Handle<StandardMaterial>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Handle<StandardMaterial> {
        self.0
            .entry(tone)
            .or_insert_with(|| {
                let mut m = materials.get(base).cloned().unwrap_or_default();
                m.base_color = tone.color();
                materials.add(m)
            })
            .clone()
    }
}

/// Shared prop meshes + fixed materials, built once at startup. Team-tinted
/// props (helmet, backwards cap) borrow [`GltfTeamMaterials`] at spawn
/// instead of owning their own material here.
#[derive(Resource)]
pub struct GearAssets {
    helmet: Handle<Mesh>,
    helmet_brim: Handle<Mesh>,
    cap_crown: Handle<Mesh>,
    cap_brim: Handle<Mesh>,
    lens: Handle<Mesh>,
    visor: Handle<Mesh>,
    eye_black: Handle<Mesh>,
    wristband: Handle<Mesh>,
    chain: Handle<Mesh>,
    dark: Handle<StandardMaterial>,
    white: Handle<StandardMaterial>,
    gold: Handle<StandardMaterial>,
}

fn build_gear_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.insert_resource(GearAssets {
        // A shell 2-3 cm clear of the skull so it reads as a helmet, not a
        // recoloured head, and never z-fights the skin. The baked skull is
        // an ellipsoid (radii 0.098 / 0.128 / 0.112 across / up / deep, see
        // `tools/build_player.py`'s HEAD_C/HEAD_R), so the shell is squashed
        // per axis by its transform at spawn and sits up and back, leaving
        // the face clear below the brow.
        helmet: meshes.add(Sphere::new(HELMET_R)),
        // The batting helmet's bill — the one shape feature that actually
        // reads as "helmet" from a close, mostly-frontal portrait shot
        // rather than just a bigger, recoloured head (Task 5 QA sweep, item
        // 1). Smaller than `cap_brim` (which reads fine at cap scale) so it
        // doesn't look bulky against the rounder helmet shell.
        helmet_brim: meshes.add(Cuboid::new(0.15, 0.016, 0.085)),
        // A dome, scaled and offset at spawn like the helmet, so its low
        // front sinks into the forehead instead of covering the eyes.
        cap_crown: meshes.add(Sphere::new(HELMET_R)),
        cap_brim: meshes.add(Cuboid::new(0.17, 0.012, 0.09)),
        lens: meshes.add(Cuboid::new(0.05, 0.036, 0.01)),
        visor: meshes.add(Cuboid::new(0.15, 0.036, 0.012)),
        eye_black: meshes.add(Cuboid::new(0.032, 0.014, 0.004)),
        wristband: meshes.add(Cylinder::new(0.04, 0.05)),
        chain: meshes.add(Torus {
            minor_radius: 0.012,
            major_radius: 0.09,
        }),
        dark: materials.add(StandardMaterial {
            base_color: Color::srgb(0.03, 0.03, 0.04),
            perceptual_roughness: 0.6,
            ..default()
        }),
        white: materials.add(StandardMaterial {
            base_color: Color::srgb(0.95, 0.95, 0.95),
            ..default()
        }),
        gold: materials.add(StandardMaterial {
            base_color: Color::srgb(0.83, 0.68, 0.21),
            metallic: 0.8,
            perceptual_roughness: 0.25,
            ..default()
        }),
    });
}

/// Unit radius of the helmet and backwards-cap shells; each is scaled per
/// axis at spawn to fit the ellipsoid skull.
const HELMET_R: f32 = 0.135;
/// Head-bone-local height of the eyes (Blender z 1.707 on the Head bone at
/// 1.50) and how far in front of the bone the face's surface sits there.
const EYE_Y: f32 = 0.207;
const FACE_Z: f32 = 0.106;

/// One spawned gear prop (marker; the owning rig tracks them in [`RigGear`]).
#[derive(Component)]
pub struct GearProp;

/// The gear prop entities this rig currently wears — despawned and rebuilt
/// whenever the look changes.
#[derive(Component, Default)]
pub struct RigGear(pub Vec<Entity>);

/// What a rig is currently dressed as. Skipping unchanged re-stamps here
/// keeps the per-pitch identity refresh from churning materials/props.
#[derive(Component, PartialEq, Clone, Copy)]
pub struct DressedAs {
    team: Team,
    appearance: PlayerAppearance,
}

impl DressedAs {
    pub fn team(&self) -> Team {
        self.team
    }
}

/// Spawns one gear prop parented to `bone` — never per-frame transform
/// copying, the prop rides the bone's own animated transform for free.
fn spawn_prop(
    commands: &mut Commands,
    bone: Entity,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    transform: Transform,
) -> Entity {
    let prop = commands
        .spawn((GearProp, Mesh3d(mesh), MeshMaterial3d(material), transform))
        .id();
    // The bone can be despawned earlier in this same command flush (a runner
    // swapped for his run-out stand-in the frame he is dressed), and adding a
    // child to a dead entity is an error the default handler panics on. Hang
    // the prop only if the bone is still there; otherwise drop it with him.
    commands.queue(move |world: &mut World| {
        if let Ok(mut bone) = world.get_entity_mut(bone) {
            bone.add_child(prop);
        } else if let Ok(prop) = world.get_entity_mut(prop) {
            prop.despawn();
        }
    });
    prop
}

/// Applies per-player skin, headwear, eyewear, arm, and chain gear
/// whenever a rig is freshly wired or its identity's look actually changed.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn dress_rigs(
    mut commands: Commands,
    rosters: Res<Rosters>,
    anims: Option<Res<RigAnimations>>,
    team_mats: Option<Res<GltfTeamMaterials>>,
    gear: Option<Res<GearAssets>>,
    mut skins: ResMut<SkinMaterials>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut rigs: Query<
        (
            Entity,
            &PlayerIdentity,
            &RigSkinMeshes,
            &RigCapMeshes,
            &RigBones,
            Option<&DressedAs>,
            Option<&mut RigGear>,
        ),
        Or<(
            Changed<PlayerIdentity>,
            Added<RigSkinMeshes>,
            Added<RigBones>,
        )>,
    >,
    mut mesh_mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
    // `Query<&mut Visibility>` idiom (Task 5 QA sweep, item 7 — the
    // `runner.rs::batter_returns` precedent): the baked cap meshes already
    // carry a `Visibility` component from spawn, so mutating in place with a
    // change-guard is a plain component write instead of an unconditional
    // `Commands::insert` re-stamp (which flags `Changed<Visibility>`
    // downstream every time, even when the value doesn't actually change).
    mut cap_visibilities: Query<&mut Visibility>,
) {
    let Some(anims) = anims else { return };
    let Some(team_mats) = team_mats else { return };
    let Some(gear) = gear else { return };
    for (rig, id, skin_meshes, cap_meshes, bones, dressed, rig_gear) in &mut rigs {
        let card = rosters.team(id.team).card(id.index);
        let appearance = card.appearance;
        let target = DressedAs {
            team: id.team,
            appearance,
        };
        if dressed.copied() == Some(target) {
            continue; // same look — per-pitch re-stamp, nothing to do
        }
        let skin = skins.get(appearance.skin, &anims.skin_material, &mut materials);
        for &mesh in &skin_meshes.0 {
            if let Ok(mut mat) = mesh_mats.get_mut(mesh) {
                mat.0 = skin.clone();
            }
        }

        // 1. Cap visibility: the baked cap only shows for `Headwear::Cap`.
        let cap_visibility = if appearance.headwear == Headwear::Cap {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        for &mesh in &cap_meshes.0 {
            if let Ok(mut vis) = cap_visibilities.get_mut(mesh)
                && *vis != cap_visibility
            {
                *vis = cap_visibility;
            }
        }

        // 2. Despawn this rig's old props before rebuilding.
        if let Some(mut rig_gear) = rig_gear {
            for e in take(&mut rig_gear.0) {
                commands.entity(e).try_despawn();
            }
        }

        // 3. Spawn fresh props for the new look.
        let team = id.team;
        let mut props = Vec::new();

        // Head-bone-local offsets below are pinned to `tools/build_player.py`'s
        // BONES/PARTS tables: the Head bone's origin sits at the neck
        // (Blender armature-space z=1.50, local +Y up, +Z toward the face),
        // and the skull ellipsoid is centred 0.195 above it with radii
        // 0.098 / 0.128 / 0.112 (across / up / deep), so it spans local Y
        // 0.07 .. 0.32 and the face surface sits at Z ≈ 0.10 by the eyes.
        // Gear must sit in that band, not near the bone origin (Y≈0.06
        // buries a prop inside the neck/collar).
        match appearance.headwear {
            Headwear::Helmet => {
                props.push(spawn_prop(
                    &mut commands,
                    bones.head,
                    gear.helmet.clone(),
                    team_mats.cap(team),
                    // Radii ≈ (0.130, 0.124, 0.135): clears the skull's sides,
                    // crown, back and ears; the front edge meets the brow.
                    Transform::from_xyz(0.0, 0.245, -0.035).with_scale(Vec3::new(0.96, 0.92, 1.0)),
                ));
                // The bill, projecting off the shell's front edge at brow
                // height (the shell front is at Z ≈ 0.10 there). Tilted ~23°
                // down off horizontal: a bill this thin reads as a bare
                // sliver face-on to the Gear tab's near-level camera, and
                // angling it presents a shaded face instead.
                props.push(spawn_prop(
                    &mut commands,
                    bones.head,
                    gear.helmet_brim.clone(),
                    team_mats.cap(team),
                    Transform::from_xyz(0.0, 0.245, 0.125)
                        .with_rotation(Quat::from_rotation_x(-0.4)),
                ));
            }
            Headwear::CapBackwards => {
                props.push(spawn_prop(
                    &mut commands,
                    bones.head,
                    gear.cap_crown.clone(),
                    team_mats.cap(team),
                    // Radii ≈ (0.113, 0.095, 0.13), centred high and a touch
                    // back so the front sinks into the forehead.
                    Transform::from_xyz(0.0, 0.27, -0.02).with_scale(Vec3::new(0.84, 0.70, 0.96)),
                ));
                props.push(spawn_prop(
                    &mut commands,
                    bones.head,
                    gear.cap_brim.clone(),
                    team_mats.cap(team),
                    Transform::from_xyz(0.0, 0.265, -0.165)
                        .with_rotation(Quat::from_rotation_x(-0.12)),
                ));
            }
            Headwear::Bare | Headwear::Cap => {}
        }

        match appearance.eyewear {
            Eyewear::Glasses => {
                for sign in [-1.0_f32, 1.0] {
                    props.push(spawn_prop(
                        &mut commands,
                        bones.head,
                        gear.lens.clone(),
                        gear.dark.clone(),
                        Transform::from_xyz(sign * 0.036, EYE_Y, FACE_Z + 0.008),
                    ));
                }
            }
            Eyewear::Shades => {
                props.push(spawn_prop(
                    &mut commands,
                    bones.head,
                    gear.visor.clone(),
                    gear.dark.clone(),
                    Transform::from_xyz(0.0, EYE_Y, FACE_Z + 0.01),
                ));
            }
            Eyewear::EyeBlack => {
                for sign in [-1.0_f32, 1.0] {
                    props.push(spawn_prop(
                        &mut commands,
                        bones.head,
                        gear.eye_black.clone(),
                        gear.dark.clone(),
                        Transform::from_xyz(sign * 0.038, EYE_Y - 0.024, FACE_Z - 0.003),
                    ));
                }
            }
            Eyewear::Bare => {}
        }

        let wristband = |commands: &mut Commands, bone: Entity| {
            spawn_prop(
                commands,
                bone,
                gear.wristband.clone(),
                gear.white.clone(),
                // The forearm bone's local +Y runs down the arm (the
                // exported rest turns the arm chain 180° about X), so +0.215
                // sits at the wrist, Blender z ≈ 0.935.
                Transform::from_xyz(0.0, 0.215, 0.0),
            )
        };
        match appearance.arms {
            Arms::WristbandL => props.push(wristband(&mut commands, bones.lower_arm_l)),
            Arms::WristbandR => props.push(wristband(&mut commands, bones.lower_arm_r)),
            Arms::WristbandsBoth => {
                props.push(wristband(&mut commands, bones.lower_arm_l));
                props.push(wristband(&mut commands, bones.lower_arm_r));
            }
            Arms::Bare => {}
        }

        if appearance.chain {
            // The baked jersey torso cube (`tools/build_player.py`'s Spine
            // part) reaches to local Z≈0.12 in front of the Spine bone — a
            // chain at Z=0.02 sits inside the mesh and z-fights invisibly
            // (confirmed via a web build screenshot). Z=0.15 clears the
            // front face by 3 cm; the original 0.19 standoff read as a
            // detached floating ring at the batter's chest once the stance
            // lean tilted the spine (playtest 2026-08-20, TODO 7).
            props.push(spawn_prop(
                &mut commands,
                bones.spine,
                gear.chain.clone(),
                gear.gold.clone(),
                Transform::from_xyz(0.0, 0.24, 0.135)
                    .with_rotation(Quat::from_rotation_x(85f32.to_radians())),
            ));
        }

        // 4. Record what's spawned and re-stamp the look.
        commands.entity(rig).try_insert((target, RigGear(props)));
    }
}

pub struct GearPlugin;

impl Plugin for GearPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SkinMaterials>()
            .add_systems(Startup, build_gear_assets)
            .add_systems(
                Update,
                dress_rigs
                    .after(crate::game::player::IdentitySet)
                    .run_if(crate::game::dressing_active),
            );
    }
}
