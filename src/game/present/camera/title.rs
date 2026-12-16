//! The title camera: a slow lap of the park behind the main menu
//! (`field::MenuBackdrop` builds it), the way a console sports game opens on
//! its stadium. Reduce motion holds one still frame.
//!
//! Leaving the menu puts the camera back exactly where `spawn_camera` left
//! it, so a game starts from the same pose it always has and nothing
//! downstream (the intro, the broadcast rig, tests pinning the opening
//! frame) can tell the menu moved it.

use std::f32::consts::TAU;

use bevy::prelude::*;

use super::{BROADCAST_EYE, BROADCAST_FOV, BROADCAST_HOME_TARGET, MainCamera};
use crate::game::field::stands_height_under;
use crate::game::variant::FieldSpec;

/// Real seconds for one full lap.
pub const LAP_SECS: f32 = 150.0;
/// Where the lap starts, as an azimuth from straight out to centre field
/// (+Z) toward third base (+X): high behind first base, looking across
/// the diamond.
const START_AZIMUTH: f32 = -0.7;
/// Horizontal distance from the lap's centre (m).
const RADIUS: f32 = 46.0;
/// The lowest the eye flies (m), and how far it keeps over the stands.
const MIN_HEIGHT: f32 = 15.0;
const STANDS_CLEARANCE: f32 = 5.0;
/// The arc either side of the eye whose stands it keeps clear of, so the
/// climb over them starts early instead of popping up at the rail.
const LOOKAHEAD: f32 = 0.5;
const LOOKAHEAD_SAMPLES: usize = 8;
/// The lap's lens (vertical, radians).
const TITLE_FOV: f32 = 48.0_f32.to_radians();

/// The title shot `t` real seconds in: eye, look-at and lens. The eye
/// circles the middle of the infield; `still` holds the opening frame.
pub fn title_shot(t: f32, field: &FieldSpec, still: bool) -> (Vec3, Vec3, f32) {
    let lap = if still { 0.0 } else { t / LAP_SECS };
    let azimuth = START_AZIMUTH + lap * TAU;
    let centre = Vec3::new(0.0, 0.0, field.pitch_distance * 1.4);
    let at = |a: f32| centre + Vec3::new(a.sin(), 0.0, a.cos()) * RADIUS;
    let floor = (0..=LOOKAHEAD_SAMPLES)
        .map(|i| {
            let a = azimuth - LOOKAHEAD + 2.0 * LOOKAHEAD * i as f32 / LOOKAHEAD_SAMPLES as f32;
            stands_height_under(at(a), field) + STANDS_CLEARANCE
        })
        .fold(MIN_HEIGHT, f32::max);
    let eye = at(azimuth).with_y(floor);
    let look = centre
        .with_y(1.0)
        .lerp(Vec3::new(0.0, 1.0, field.pitch_distance), 0.5);
    (eye, look, TITLE_FOV)
}

/// Flies the main camera round the park while the menu is up.
pub(super) fn fly_title_camera(
    time: Res<Time<Real>>,
    field: Res<FieldSpec>,
    motion: Option<Res<crate::game::settings::Settings>>,
    mut camera: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    let still = motion.is_some_and(|s| s.reduce_motion);
    let (eye, look, fov) = title_shot(time.elapsed_secs(), &field, still);
    for (mut transform, mut projection) in &mut camera {
        *transform = Transform::from_translation(eye).looking_at(look, Vec3::Y);
        if let Projection::Perspective(p) = &mut *projection {
            p.fov = fov;
        }
    }
}

/// Leaving the menu: the camera goes back to its spawn pose.
pub(super) fn restore_camera(
    mut camera: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    for (mut transform, mut projection) in &mut camera {
        *transform =
            Transform::from_translation(BROADCAST_EYE).looking_at(BROADCAST_HOME_TARGET, Vec3::Y);
        if let Projection::Perspective(p) = &mut *projection {
            p.fov = BROADCAST_FOV;
        }
    }
}

#[cfg(test)]
#[path = "title.test.rs"]
mod tests;
