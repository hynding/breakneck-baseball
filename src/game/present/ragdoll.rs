//! Ragdolls: when a car knocks a fielder down ([`traffic::CarHit`]), his rig
//! is hidden and a jointed stand-in — torso, head, arms and legs as dynamic
//! capsules on spherical joints — is thrown along the hit. When he gets back
//! up (`traffic::Knocked` removed) the stand-in goes and the rig shows again.
//!
//! The stand-in is a separate set of bodies, so the rig itself is never
//! posed by physics: all rig motion still flows through `animation`. The
//! parts sit in their own collision group, which meets the ground and the
//! park's solid props but not the ball, the players, the cars or each other
//! (the joints hold the body together).

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::game::ball::{BALL_GROUP, PLAYER_GROUP};
use crate::game::traffic::{CAR_GROUP, CarHit, Knocked};
use crate::game::{GameState, GameplayEntity};

/// The collision group ragdoll parts sit in.
pub const RAGDOLL_GROUP: Group = Group::GROUP_4;

/// Which groups a ragdoll part collides with: everything but the ball,
/// the player capsules, the cars and other parts.
pub fn ragdoll_filter() -> Group {
    !(BALL_GROUP | PLAYER_GROUP | CAR_GROUP | RAGDOLL_GROUP)
}

/// A part of the ragdoll standing in for `player`.
#[derive(Component, Debug, Clone, Copy)]
pub struct RagdollPart {
    pub player: Entity,
}

/// One body part: its centre relative to the feet (turned with the
/// player's facing), capsule half height and radius, and the joint to the
/// torso (anchor on the torso, anchor on the part).
struct PartSpec {
    centre: Vec3,
    half_height: f32,
    radius: f32,
    skin: bool,
    joint: Option<(Vec3, Vec3)>,
}

/// Torso first; every other part hangs off it.
fn parts() -> [PartSpec; 6] {
    [
        // Torso.
        PartSpec {
            centre: Vec3::new(0.0, 1.15, 0.0),
            half_height: 0.22,
            radius: 0.17,
            skin: false,
            joint: None,
        },
        // Head.
        PartSpec {
            centre: Vec3::new(0.0, 1.68, 0.0),
            half_height: 0.02,
            radius: 0.12,
            skin: true,
            joint: Some((Vec3::new(0.0, 0.42, 0.0), Vec3::new(0.0, -0.12, 0.0))),
        },
        // Arms.
        PartSpec {
            centre: Vec3::new(-0.27, 1.15, 0.0),
            half_height: 0.22,
            radius: 0.05,
            skin: false,
            joint: Some((Vec3::new(-0.27, 0.26, 0.0), Vec3::new(0.0, 0.26, 0.0))),
        },
        PartSpec {
            centre: Vec3::new(0.27, 1.15, 0.0),
            half_height: 0.22,
            radius: 0.05,
            skin: false,
            joint: Some((Vec3::new(0.27, 0.26, 0.0), Vec3::new(0.0, 0.26, 0.0))),
        },
        // Legs.
        PartSpec {
            centre: Vec3::new(-0.1, 0.45, 0.0),
            half_height: 0.33,
            radius: 0.07,
            skin: false,
            joint: Some((Vec3::new(-0.1, -0.38, 0.0), Vec3::new(0.0, 0.32, 0.0))),
        },
        PartSpec {
            centre: Vec3::new(0.1, 0.45, 0.0),
            half_height: 0.33,
            radius: 0.07,
            skin: false,
            joint: Some((Vec3::new(0.1, -0.38, 0.0), Vec3::new(0.0, 0.32, 0.0))),
        },
    ]
}

/// Throws a ragdoll for every player a car hit, and hides his rig.
fn spawn_ragdolls(
    mut hits: MessageReader<CarHit>,
    mut players: Query<(&Transform, &mut Visibility)>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for hit in hits.read() {
        let Ok((tf, mut vis)) = players.get_mut(hit.player) else {
            continue;
        };
        *vis = Visibility::Hidden;
        let feet = Vec3::new(hit.pos.x, 0.0, hit.pos.z);
        let turn = Quat::from_rotation_y(tf.rotation.to_euler(EulerRot::YXZ).0);
        let cloth = materials.add(StandardMaterial {
            base_color: Color::srgb(0.9, 0.9, 0.88),
            perceptual_roughness: 0.8,
            ..default()
        });
        let skin = materials.add(StandardMaterial {
            base_color: Color::srgb(0.78, 0.6, 0.48),
            perceptual_roughness: 0.7,
            ..default()
        });
        // A tumble about the axis across the car's path.
        let spin = Vec3::Y.cross(hit.vel).normalize_or_zero() * -6.0;
        let mut torso = None;
        for part in parts() {
            let id = commands
                .spawn((
                    RagdollPart { player: hit.player },
                    GameplayEntity,
                    Mesh3d(meshes.add(Capsule3d::new(part.radius, part.half_height * 2.0))),
                    MeshMaterial3d(if part.skin {
                        skin.clone()
                    } else {
                        cloth.clone()
                    }),
                    Transform::from_translation(feet + turn * part.centre).with_rotation(turn),
                    RigidBody::Dynamic,
                    Collider::capsule_y(part.half_height, part.radius),
                    ColliderMassProperties::Density(1000.0),
                    CollisionGroups::new(RAGDOLL_GROUP, ragdoll_filter()),
                    Friction::coefficient(0.8),
                    Damping {
                        linear_damping: 0.3,
                        angular_damping: 0.8,
                    },
                    Velocity {
                        linvel: hit.vel,
                        angvel: spin,
                    },
                ))
                .id();
            match (torso, part.joint) {
                (None, _) => torso = Some(id),
                (Some(parent), Some((on_torso, on_part))) => {
                    let joint = SphericalJointBuilder::new()
                        .local_anchor1(on_torso)
                        .local_anchor2(on_part);
                    commands.entity(id).insert(ImpulseJoint::new(parent, joint));
                }
                (Some(_), None) => {}
            }
        }
    }
}

/// Clears a player's ragdoll and shows his rig again once he is back up.
fn clear_ragdolls(
    mut up: RemovedComponents<Knocked>,
    parts: Query<(Entity, &RagdollPart)>,
    mut players: Query<&mut Visibility>,
    mut commands: Commands,
) {
    for player in up.read() {
        for (entity, part) in &parts {
            if part.player == player {
                commands.entity(entity).despawn();
            }
        }
        if let Ok(mut vis) = players.get_mut(player) {
            *vis = Visibility::Inherited;
        }
    }
}

pub struct RagdollPlugin;

impl Plugin for RagdollPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (spawn_ragdolls, clear_ragdolls)
                .chain()
                .after(crate::game::GameplayOrder::Rigs)
                .run_if(in_state(GameState::Playing)),
        );
    }
}

#[cfg(test)]
#[path = "ragdoll.test.rs"]
mod tests;
