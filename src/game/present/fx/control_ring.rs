//! The control ring: a bright ring at the feet of the fielder a human
//! defense is playing the ball with (`fielding::ControlledFielder`), so the
//! player always knows who the stick moves — and who the switch button just
//! handed the ball to. Hidden whenever nobody is under human control (a CPU
//! defense, the Auto fielding setting, no live ball). Purely cosmetic: it
//! only reads the fielder's transform.

use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use crate::game::GameplayEntity;
use crate::game::fielding::ControlledFielder;
use crate::game::theme::Theme;

/// Ring radius (m): a little wider than a fielder's stance.
const RING_RADIUS: f32 = 0.85;
/// Height above the turf: over the shadow and the chalk.
const RING_Y: f32 = 0.05;

#[derive(Component)]
pub(super) struct ControlRing;

pub(super) fn spawn_control_ring(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    theme: Res<Theme>,
) {
    commands.spawn((
        ControlRing,
        GameplayEntity,
        Mesh3d(meshes.add(Torus {
            minor_radius: 0.06,
            major_radius: RING_RADIUS,
        })),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: theme.ui.accent.with_alpha(0.9),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        })),
        Transform::from_xyz(0.0, -5.0, 0.0),
        NotShadowCaster,
        Visibility::Hidden,
    ));
}

/// Keeps the ring under the controlled fielder; hidden when there is none.
pub(super) fn follow_controlled_fielder(
    controlled: Res<ControlledFielder>,
    fielders: Query<&GlobalTransform, Without<ControlRing>>,
    mut ring_q: Query<(&mut Transform, &mut Visibility), With<ControlRing>>,
) {
    let Ok((mut tf, mut visibility)) = ring_q.single_mut() else {
        return;
    };
    let at = controlled.0.and_then(|man| fielders.get(man).ok());
    let Some(at) = at else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    let p = at.translation();
    tf.translation = Vec3::new(p.x, RING_Y, p.z);
    visibility.set_if_neq(Visibility::Inherited);
}
