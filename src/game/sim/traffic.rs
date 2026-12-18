//! Traffic: in a park with a road (`FieldSpec::road`, the Picket Fence
//! Yard's street) a car drives through now and then. A fielder standing in
//! its lane is knocked down — [`Knocked`] for the road's `stun_secs`, out of
//! the play (no chases, no covers) — and the presentation throws a ragdoll
//! in his place (`present::ragdoll`, fed by [`CarHit`]). The ball caroms
//! off a car like off anything solid.
//!
//! Cars come at random intervals, but from a seeded stream: the gap before
//! car `n` is a hash of the game's salt (the clock at game start, as the CPU
//! uses) and `n`, so a game replays exactly. Nothing here touches the rules,
//! the score or the bases.

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::game::ball::BALL_GROUP;
use crate::game::park::Road;
use crate::game::player::Fielder;
use crate::game::variant::FieldSpec;
use crate::game::{GameState, GameplayEntity};

/// The collision group cars sit in: they meet the ball and nothing else
/// (fielders are knocked down by [`knock_down`], not by contact forces).
pub const CAR_GROUP: Group = Group::GROUP_3;

/// A car's body: length (along the road), height, width (m).
pub const CAR_SIZE: Vec3 = Vec3::new(4.4, 1.4, 1.9);

/// How close (m) to a car's side a fielder can stand before it hits him.
const HIT_MARGIN: f32 = 0.35;

/// A car on the road.
#[derive(Component, Debug, Clone, Copy)]
pub struct Car {
    /// +1 drives toward +X, −1 toward −X.
    pub dir: f32,
    pub speed: f32,
}

/// A fielder a car knocked down: out of the play until `until` (virtual
/// seconds).
#[derive(Component, Debug, Clone, Copy)]
pub struct Knocked {
    pub until: f32,
}

/// A car hit a player: `player` was at `pos`, thrown along `vel`.
#[derive(Message, Debug, Clone, Copy)]
pub struct CarHit {
    pub player: Entity,
    pub pos: Vec3,
    pub vel: Vec3,
}

/// The car schedule for this game.
#[derive(Resource, Debug, Default, Clone)]
pub struct Traffic {
    /// The game's seed (clock at game start).
    pub salt: f32,
    /// Cars sent so far.
    pub sent: u32,
    /// When the next car enters (virtual seconds); `None` until first planned.
    pub next_at: Option<f32>,
}

impl Traffic {
    /// Seconds between car `n` and the one before it: half to one and a half
    /// times the road's mean gap, from the seeded hash.
    pub fn gap(&self, road: &Road, n: u32) -> f32 {
        road.mean_gap_secs * (0.5 + crate::game::ai::hash01(self.salt + n as f32 * 7.31 + 0.5))
    }

    /// Which way car `n` drives (alternating, with the hash picking the
    /// first).
    pub fn dir(&self, n: u32) -> f32 {
        let first = if crate::game::ai::hash01(self.salt * 0.37 + 1.9) < 0.5 {
            1.0
        } else {
            -1.0
        };
        if n.is_multiple_of(2) { first } else { -first }
    }
}

fn reset_traffic(mut traffic: ResMut<Traffic>, time: Res<Time>) {
    *traffic = Traffic {
        salt: time.elapsed_secs(),
        ..default()
    };
}

/// Sends the next car when it is due, and drives the ones on the road,
/// removing each once it has left the far end.
#[allow(clippy::too_many_arguments)]
fn drive_cars(
    time: Res<Time>,
    field: Res<FieldSpec>,
    mut traffic: ResMut<Traffic>,
    mut cars: Query<(Entity, &Car, &mut Transform)>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(road) = field.road else {
        return;
    };
    let now = time.elapsed_secs();
    let dt = time.delta_secs();
    for (entity, car, mut tf) in &mut cars {
        tf.translation.x += car.dir * car.speed * dt;
        if tf.translation.x.abs() > road.half_length + CAR_SIZE.x {
            commands.entity(entity).despawn();
        }
    }
    let n = traffic.sent;
    let first = now + traffic.gap(&road, n);
    let due = *traffic.next_at.get_or_insert(first);
    if now < due {
        return;
    }
    let dir = traffic.dir(n);
    // Drive on the right: +X traffic in the near lane.
    let lane = road.z - dir * road.half_width / 2.0;
    spawn_car(
        &mut commands,
        &mut meshes,
        &mut materials,
        Vec3::new(-dir * road.half_length, 0.0, lane),
        dir,
        road.speed,
        crate::game::ai::hash01(traffic.salt + n as f32 * 3.7),
    );
    traffic.sent += 1;
    traffic.next_at = Some(now + traffic.gap(&road, n + 1));
}

/// A car: a painted body and a darker cabin, kinematic, solid to the ball.
/// `paint` (0..1) picks its colour.
pub fn spawn_car(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    at: Vec3,
    dir: f32,
    speed: f32,
    paint: f32,
) -> Entity {
    const PAINTS: [Color; 5] = [
        Color::srgb(0.70, 0.12, 0.10),
        Color::srgb(0.12, 0.25, 0.55),
        Color::srgb(0.85, 0.85, 0.82),
        Color::srgb(0.15, 0.15, 0.16),
        Color::srgb(0.85, 0.65, 0.15),
    ];
    let color = PAINTS[((paint * PAINTS.len() as f32) as usize).min(PAINTS.len() - 1)];
    let body_h = CAR_SIZE.y * 0.55;
    commands
        .spawn((
            Car { dir, speed },
            GameplayEntity,
            Mesh3d(meshes.add(Cuboid::new(CAR_SIZE.x, body_h, CAR_SIZE.z))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                perceptual_roughness: 0.35,
                metallic: 0.3,
                ..default()
            })),
            Transform::from_translation(at + Vec3::Y * (0.25 + body_h / 2.0)),
            RigidBody::KinematicPositionBased,
            Collider::cuboid(CAR_SIZE.x / 2.0, CAR_SIZE.y / 2.0, CAR_SIZE.z / 2.0),
            CollisionGroups::new(CAR_GROUP, BALL_GROUP),
        ))
        .with_children(|car| {
            car.spawn((
                Mesh3d(meshes.add(Cuboid::new(
                    CAR_SIZE.x * 0.5,
                    CAR_SIZE.y * 0.4,
                    CAR_SIZE.z * 0.92,
                ))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: Color::srgb(0.08, 0.1, 0.13),
                    perceptual_roughness: 0.15,
                    ..default()
                })),
                Transform::from_xyz(-dir * 0.2, body_h / 2.0 + CAR_SIZE.y * 0.2, 0.0),
            ));
        })
        .id()
}

/// Whether a player standing at `player` is in the way of a car at `car`.
pub fn car_hits(car: Vec3, player: Vec3) -> bool {
    (player.x - car.x).abs() <= CAR_SIZE.x / 2.0 + HIT_MARGIN
        && (player.z - car.z).abs() <= CAR_SIZE.z / 2.0 + HIT_MARGIN
}

/// Knocks down any fielder a car reaches, and keeps the knocked ones still
/// (no chase, no cover — fielding skips them) until they get back up.
fn knock_down(
    time: Res<Time>,
    field: Res<FieldSpec>,
    cars: Query<(&Car, &Transform)>,
    mut fielders: Query<(
        Entity,
        &Fielder,
        &Transform,
        &mut crate::game::animation::MoveIntent,
        Option<&Knocked>,
    )>,
    mut hits: MessageWriter<CarHit>,
    mut commands: Commands,
) {
    let Some(road) = field.road else {
        return;
    };
    let now = time.elapsed_secs();
    for (entity, fielder, tf, mut intent, knocked) in &mut fielders {
        match knocked {
            Some(k) if now >= k.until => {
                // Back up: walk back to his spot (a play still live hands
                // him a new target next frame anyway).
                commands.entity(entity).remove::<Knocked>();
                intent.target = field.fielder_positions.get(fielder.index).copied();
            }
            Some(_) => {
                intent.target = None;
            }
            None => {
                let hit = cars
                    .iter()
                    .find(|(_, car_tf)| car_hits(car_tf.translation, tf.translation));
                if let Some((car, _)) = hit {
                    intent.target = None;
                    commands.entity(entity).insert(Knocked {
                        until: now + road.stun_secs,
                    });
                    hits.write(CarHit {
                        player: entity,
                        pos: tf.translation,
                        vel: Vec3::new(car.dir * car.speed * 1.1, 4.0, 0.0),
                    });
                }
            }
        }
    }
}

pub struct TrafficPlugin;

impl Plugin for TrafficPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Traffic>()
            .add_message::<CarHit>()
            .add_systems(crate::game::game_start(), reset_traffic)
            .add_systems(
                Update,
                (drive_cars, knock_down)
                    .chain()
                    .in_set(crate::game::GameplayOrder::Fielding)
                    .after(crate::game::fielding::FieldingChain)
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

#[cfg(test)]
#[path = "traffic.test.rs"]
mod tests;
