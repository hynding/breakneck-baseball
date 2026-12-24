//! Team palette, rig construction/spawning, per-frame recolouring, and the
//! identity sync that keeps every seated rig's [`PlayerIdentity`] matching
//! the live game.

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::game::animation::{
    LimbKind, MoundFooting, MoveIntent, RestFacing, RigBaseY, RigLimb, bat_idle_rotation,
};
use crate::game::ball::PLAYER_GROUP;
use crate::game::jersey::attach_jerseys;
use crate::game::model_assets::{GltfJerseyMesh, GltfTeamMaterials};
use crate::game::roster::{RosterRole, Rosters};
use crate::game::rules::BattingOrder;
use crate::game::theme::{PlayerModelId, PlayerTemplate, Theme};
use crate::game::variant::FieldSpec;
use crate::game::{GameplayEntity, ScoreBoard, Team};

use super::{
    BatPivot, Batter, CatcherRole, FacingDirection, Fielder, GltfRig, Pitcher, PlateUmpire,
    RigUnit, RigUnitTag, Umpire,
};

/// Where the batter stands: the centre of his side of the right-handed
/// batter's box (+X of the plate, docs/BASEBALL.md); a left-hander stands
/// at its mirror, −X (`runner::batter_returns`). Public so the camera
/// framing tests can prove the duel shot really contains him.
pub const BATTER_STAND_X: f32 = 0.7;

/// The rig's authored height (tools/build_player.py) — spikes to helmet.
/// Public for the same framing tests.
pub const RIG_HEIGHT_M: f32 = 1.85;

/// Which template material a rig child wears.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Jersey,
    Cap,
    Skin,
    Bat,
}

/// Tag on every recolourable rig child. `pub(super)` — `recolor_teams`
/// (`pub(super)`, called from `PlayerPlugin::build` in `mod.rs`) queries it
/// by reference, and edition 2024's `private_interfaces` lint requires the
/// query's component type to be at least as visible as the system function.
#[derive(Component)]
pub(super) struct RigPart {
    unit: RigUnit,
    part: PartKind,
}

// ── Team palette ──────────────────────────────────────────────────────────────

/// Shared material handles for one team's template.
pub(crate) struct RigMaterials {
    jersey: Handle<StandardMaterial>,
    cap: Handle<StandardMaterial>,
    skin: Handle<StandardMaterial>,
    bat: Handle<StandardMaterial>,
}

/// Both teams' rig materials, built once per game from the theme.
#[derive(Resource)]
pub(crate) struct TeamPalette {
    home: RigMaterials,
    away: RigMaterials,
}

impl TeamPalette {
    pub(crate) fn for_team(&self, team: Team) -> &RigMaterials {
        match team {
            Team::Home => &self.home,
            Team::Away => &self.away,
        }
    }
}

pub(crate) fn build_materials(
    materials: &mut Assets<StandardMaterial>,
    template: &PlayerTemplate,
) -> RigMaterials {
    let mut solid = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.8,
            ..default()
        })
    };
    RigMaterials {
        jersey: solid(template.jersey),
        cap: solid(template.cap),
        skin: solid(template.skin),
        bat: solid(template.bat),
    }
}

/// The umpires' blacks — a fixed look, deliberately outside the theme's
/// team templates so the crew reads as neutral in every palette.
fn umpire_materials(materials: &mut Assets<StandardMaterial>) -> RigMaterials {
    build_materials(
        materials,
        &PlayerTemplate {
            jersey: Color::srgb(0.15, 0.16, 0.19),
            cap: Color::srgb(0.05, 0.05, 0.06),
            pants: Color::srgb(0.30, 0.31, 0.33),
            skin: Color::srgb(0.85, 0.66, 0.5),
            bat: Color::srgb(0.3, 0.3, 0.3),
        },
    )
}

// ── Spawning ──────────────────────────────────────────────────────────────────

/// Shared mesh handles for the Blocky rig, held inside [`RigModel::Blocky`].
pub struct RigMeshes {
    torso: Handle<Mesh>,
    head: Handle<Mesh>,
    cap: Handle<Mesh>,
    brim: Handle<Mesh>,
    bat: Handle<Mesh>,
    limb: Handle<Mesh>,
}

/// How rigs are constructed this game — replaces `RigMeshes` as the
/// resource; Blocky keeps its meshes inside the arm.
#[derive(Resource)]
pub enum RigModel {
    Blocky(RigMeshes),
    Gltf { scene: Handle<Scene> },
}

/// Constructs the [`RigModel`] for the active theme's `player_model` — the
/// model seam: a future humanoid model is a new arm here (its own meshes —
/// and richer poses behind the same `AnimClip` names). Shared by
/// `spawn_players` and (in debug builds) the Creator's preview rig, so both
/// build rigs the exact same way.
pub(crate) fn build_rig_model(
    meshes: &mut Assets<Mesh>,
    asset_server: &AssetServer,
    player_model: PlayerModelId,
) -> RigModel {
    match player_model {
        PlayerModelId::Blocky => RigModel::Blocky(RigMeshes {
            torso: meshes.add(Capsule3d::new(0.3, 0.9)),
            head: meshes.add(Sphere::new(0.18)),
            cap: meshes.add(Cylinder::new(0.19, 0.09)),
            brim: meshes.add(Cuboid::new(0.26, 0.03, 0.16)),
            bat: meshes.add(Cylinder::new(0.032, 0.84)),
            limb: meshes.add(Cylinder::new(0.055, 0.5)),
        }),
        PlayerModelId::Gltf(_) => RigModel::Gltf {
            // Handle now, bytes async: the scene fills in when loaded, so
            // there is no menu-vs-load race to gate.
            scene: asset_server.load(
                bevy::gltf::GltfAssetLabel::Scene(0)
                    .from_asset(crate::game::model_assets::player_model_path()),
            ),
        },
    }
}

/// Builds the team palette and every player rig for the current field.
pub(super) fn spawn_players(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    field: Res<FieldSpec>,
    theme: Res<Theme>,
    asset_server: Res<AssetServer>,
) {
    let palette = TeamPalette {
        home: build_materials(&mut materials, &theme.home),
        away: build_materials(&mut materials, &theme.away),
    };
    let rig_model = build_rig_model(&mut meshes, &asset_server, theme.player_model);
    let jersey_assets = crate::game::jersey::make_assets(&mut meshes, &mut materials);

    // Top of the 1st: Away bats, Home fields.
    let defense = palette.for_team(Team::Home);
    let offense = palette.for_team(Team::Away);

    // Pitcher, standing on the rubber.
    let pitcher = spawn_rig(
        &mut commands,
        &rig_model,
        RigUnit::Defense,
        defense,
        Vec3::new(0.0, 0.6 + 0.25, field.pitch_distance),
        -1.0,
    );
    commands
        .entity(pitcher)
        .insert(Pitcher)
        .insert(RestFacing(rest_facing(-1.0)))
        // Regulation mound per docs/BASEBALL.md: 18 ft across (2.74 m
        // radius); the rig stands 0.25 m above the infield on its top.
        .insert(MoundFooting {
            centre: Vec3::new(0.0, 0.6 + 0.25, field.pitch_distance),
            radius: 2.74,
            rise: 0.25,
        })
        .insert(RosterRole::Pitcher);
    attach_jerseys(&mut commands, pitcher, &jersey_assets);

    // Fielders at the spec's spots.
    for (index, spot) in field.fielder_positions.iter().enumerate() {
        // Everyone faces the plate. The catcher sits behind it, so for him
        // that is out toward the pitcher (+Z), not toward the backstop.
        let catcher = spot.z < 0.0;
        let facing = if catcher { 1.0 } else { -1.0 };
        let fielder = spawn_rig(
            &mut commands,
            &rig_model,
            RigUnit::Defense,
            defense,
            *spot + Vec3::Y * 0.6,
            facing,
        );
        commands
            .entity(fielder)
            .insert(Fielder { index })
            .insert(RestFacing(rest_facing(facing)))
            .insert(RosterRole::Fielder(index));
        attach_jerseys(&mut commands, fielder, &jersey_assets);
        if catcher {
            commands.entity(fielder).insert(CatcherRole);
        }
    }

    // The umpiring crew, in their own blacks (never recoloured). The plate
    // umpire faces the field from behind home; the rest face the plate.
    let umpire_mats = umpire_materials(&mut materials);
    for (i, spot) in field.umpire_positions.iter().enumerate() {
        let facing = if spot.z < 0.0 { 1.0 } else { -1.0 };
        let umpire = spawn_rig(
            &mut commands,
            &rig_model,
            RigUnit::Umpire,
            &umpire_mats,
            *spot + Vec3::Y * 0.6,
            facing,
        );
        commands.entity(umpire).insert(Umpire);
        if i == 0 && spot.z < 0.0 {
            commands.entity(umpire).insert(PlateUmpire);
        }
    }

    // Batter in the right-handed box beside the plate, holding the bat on a
    // swing pivot. He stands side-on to the pitcher, facing the plate (−X),
    // as a real batter does in the box (per docs/BASEBALL.md).
    let batter = spawn_rig(
        &mut commands,
        &rig_model,
        RigUnit::Batter,
        offense,
        Vec3::new(BATTER_STAND_X, 0.6, 0.0),
        1.0,
    );
    commands.entity(batter).insert(
        Transform::from_xyz(BATTER_STAND_X, 0.6, 0.0)
            .with_rotation(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2)),
    );
    attach_jerseys(&mut commands, batter, &jersey_assets);
    commands.insert_resource(jersey_assets);
    commands
        .entity(batter)
        .insert(Batter)
        .insert(RosterRole::Batter);
    // The bat is a mesh child only for Blocky — in glTF it's a bone under
    // the skeleton, wired up alongside the rest of the rig (Task 5).
    if let RigModel::Blocky(meshes) = &rig_model {
        commands.entity(batter).with_children(|rig| {
            rig.spawn((
                BatPivot,
                Transform::from_translation(Vec3::new(-0.25, 0.45, 0.0))
                    .with_rotation(bat_idle_rotation()),
                Visibility::default(),
            ))
            .with_children(|pivot| {
                pivot.spawn((
                    RigPart {
                        unit: RigUnit::Batter,
                        part: PartKind::Bat,
                    },
                    Mesh3d(meshes.bat.clone()),
                    MeshMaterial3d(offense.bat.clone()),
                    Transform::from_xyz(0.0, 0.46, 0.0),
                ));
            });
        });
    }

    commands.insert_resource(palette);
    commands.insert_resource(rig_model);
}

/// Spawns one player rig root and returns the entity so the caller can
/// attach role markers or extras. The [`RigModel`] decides the children: the
/// Blocky arm builds the body/head/cap/limb meshes verbatim, the Gltf arm
/// hangs a `SceneRoot` off the root (the skeleton wires up async — Task 5).
pub(crate) fn spawn_rig(
    commands: &mut Commands,
    model: &RigModel,
    unit: RigUnit,
    mats: &RigMaterials,
    position: Vec3,
    facing: f32,
) -> Entity {
    let root = commands
        .spawn((
            GameplayEntity,
            FacingDirection(Vec3::Z * facing),
            RigUnitTag(unit),
            Transform::from_translation(position).with_rotation(rest_facing(facing)),
            Visibility::default(),
            RigidBody::KinematicPositionBased,
            Collider::capsule_y(0.6, 0.4),
            CollisionGroups::new(PLAYER_GROUP, Group::ALL),
            MoveIntent::default(),
            RigBaseY(position.y),
        ))
        .id();
    match model {
        RigModel::Blocky(meshes) => {
            commands.entity(root).with_children(|rig| {
                rig.spawn((
                    RigPart {
                        unit,
                        part: PartKind::Jersey,
                    },
                    Mesh3d(meshes.torso.clone()),
                    MeshMaterial3d(mats.jersey.clone()),
                    Transform::default(),
                ));
                rig.spawn((
                    RigPart {
                        unit,
                        part: PartKind::Skin,
                    },
                    Mesh3d(meshes.head.clone()),
                    MeshMaterial3d(mats.skin.clone()),
                    Transform::from_xyz(0.0, 0.78, 0.0),
                ));
                rig.spawn((
                    RigPart {
                        unit,
                        part: PartKind::Cap,
                    },
                    Mesh3d(meshes.cap.clone()),
                    MeshMaterial3d(mats.cap.clone()),
                    Transform::from_xyz(0.0, 0.93, 0.0),
                ));
                rig.spawn((
                    RigPart {
                        unit,
                        part: PartKind::Cap,
                    },
                    Mesh3d(meshes.brim.clone()),
                    MeshMaterial3d(mats.cap.clone()),
                    Transform::from_xyz(0.0, 0.9, 0.19),
                ));
                for (kind, x, y) in [
                    (LimbKind::ArmL, 0.36, 0.30),
                    (LimbKind::ArmR, -0.36, 0.30),
                    (LimbKind::LegL, 0.14, -0.40),
                    (LimbKind::LegR, -0.14, -0.40),
                ] {
                    rig.spawn((
                        RigLimb { kind },
                        Transform::from_xyz(x, y, 0.0),
                        Visibility::default(),
                    ))
                    .with_children(|joint| {
                        joint.spawn((
                            RigPart {
                                unit,
                                part: PartKind::Jersey,
                            },
                            Mesh3d(meshes.limb.clone()),
                            MeshMaterial3d(mats.jersey.clone()),
                            Transform::from_xyz(0.0, -0.26, 0.0),
                        ));
                    });
                }
            });
        }
        RigModel::Gltf { scene } => {
            commands.entity(root).insert(GltfRig).with_children(|rig| {
                rig.spawn((
                    SceneRoot(scene.clone()),
                    // Model origin is at the feet; the root floats at
                    // collider-center height, so drop the scene to ground.
                    Transform::from_xyz(0.0, -position.y, 0.0),
                ));
            });
        }
    }
    root
}

/// The rotation a rig spawned with `facing` (the sign of its +Z look, as
/// [`spawn_rig`] takes it) settles back to when it has nowhere to go.
pub(crate) fn rest_facing(facing: f32) -> Quat {
    if facing < 0.0 {
        Quat::from_rotation_y(std::f32::consts::PI)
    } else {
        Quat::IDENTITY
    }
}

// ── Systems ───────────────────────────────────────────────────────────────────

/// Dresses the defense in the fielding team's template and the batter in the
/// batting team's whenever the scoreboard changes (covers half-inning flips;
/// reassigning shared handles is cheap).
pub(super) fn recolor_teams(
    score: Res<ScoreBoard>,
    palette: Option<Res<TeamPalette>>,
    mut parts: Query<(&RigPart, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    if !score.is_changed() {
        return;
    }
    let Some(palette) = palette else {
        return;
    };
    for (rig_part, mut material) in &mut parts {
        let team = match rig_part.unit {
            RigUnit::Defense => score.fielding_team(),
            RigUnit::Batter => score.batting_team(),
            // Umpires keep their blacks through every half-inning.
            RigUnit::Umpire => continue,
        };
        let mats = palette.for_team(team);
        material.0 = match rig_part.part {
            PartKind::Jersey => mats.jersey.clone(),
            PartKind::Cap => mats.cap.clone(),
            PartKind::Skin => mats.skin.clone(),
            PartKind::Bat => mats.bat.clone(),
        };
    }
}

/// glTF twin of [`recolor_teams`]: dresses tagged skinned meshes in the
/// current sides' tints; umpires get their blacks once and are skipped
/// after. Also fires for freshly-tagged meshes so a rig wired mid-inning
/// starts dressed instead of waiting for the next scoreboard change.
pub(super) fn recolor_gltf(
    score: Res<ScoreBoard>,
    mats: Option<Res<GltfTeamMaterials>>,
    added: Query<(), Added<GltfJerseyMesh>>,
    mut meshes: Query<(&GltfJerseyMesh, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let Some(mats) = mats else { return };
    if !score.is_changed() && added.is_empty() {
        return;
    }
    for (tag, mut material) in &mut meshes {
        let handle = match tag.unit {
            RigUnit::Umpire => mats.umpire(tag.part),
            RigUnit::Defense => mats.part(tag.part, score.fielding_team()),
            RigUnit::Batter => mats.part(tag.part, score.batting_team()),
        };
        material.0 = handle;
    }
}

/// Keeps every seated rig's [`crate::game::roster::PlayerIdentity`] matching
/// the live game: re-stamps on scoreboard flips (the defense becomes the
/// other team's nine), batting-order advances (the batter rig becomes the
/// next hitter), and roster rewrites (substitutions, dev file reloads).
/// Inserting is the change signal — `dress_jerseys` chains after this and
/// watches `Changed<PlayerIdentity>`. `pub(crate)` and registered from
/// `JerseyPlugin` (not here) so the two chain together with Bevy's
/// auto-inserted sync point.
pub(crate) fn sync_identities(
    score: Res<ScoreBoard>,
    order: Res<BattingOrder>,
    rosters: Res<Rosters>,
    mut commands: Commands,
    rigs: Query<(Entity, &RosterRole)>,
    added: Query<(), Added<RosterRole>>,
) {
    let refresh =
        score.is_changed() || order.is_changed() || rosters.is_changed() || !added.is_empty();
    if !refresh {
        return;
    }
    for (entity, role) in &rigs {
        commands
            .entity(entity)
            .insert(role.identity(&score, &order, &rosters));
    }
}
