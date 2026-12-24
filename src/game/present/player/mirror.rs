//! The left-handed batter: one rig, mirrored.
//!
//! A lefty stands in the first-base-side box with the batter rig's root
//! scaled −1 on X (`runner::batter_returns` sets it), so every authored
//! stance, swing, fidget and the bat itself play as the exact mirror of
//! the right-hander's — no second set of clips. A negative scale flips
//! triangle winding, which back-face culling would turn inside out, so this
//! system swaps the mirrored rig's materials for cull-free copies (normals
//! stay correct: the mirror carries them along). Lettered jersey quads are
//! flipped back on their own X instead, so names and numbers read the
//! right way round; they keep their own materials, which `dress_jerseys`
//! re-textures in place.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::game::jersey::JerseyQuad;

use super::Batter;

/// Material copies made for a mirrored rig, both ways round.
#[derive(Default)]
pub(super) struct MirrorCache {
    /// Original material → its cull-free copy.
    copies: HashMap<AssetId<StandardMaterial>, Handle<StandardMaterial>>,
    /// Copy → the original it was made from.
    originals: HashMap<AssetId<StandardMaterial>, Handle<StandardMaterial>>,
}

/// Keeps a mirrored batter's meshes on cull-free materials and his
/// lettering reading forwards, and puts both back when a right-hander
/// steps in. Runs after every system that assigns rig materials.
#[allow(clippy::type_complexity)]
pub(super) fn mirror_batter(
    batters: Query<(Entity, &Transform), With<Batter>>,
    children: Query<&Children>,
    mut meshes: Query<&mut MeshMaterial3d<StandardMaterial>, Without<JerseyQuad>>,
    mut quads: Query<&mut Transform, (With<JerseyQuad>, Without<Batter>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut cache: Local<MirrorCache>,
) {
    for (batter, root) in &batters {
        let mirrored = root.scale.x < 0.0;
        for entity in children.iter_descendants(batter) {
            if let Ok(mut quad) = quads.get_mut(entity) {
                let want = if mirrored { -1.0 } else { 1.0 };
                if quad.scale.x.signum() != want {
                    quad.scale.x = -quad.scale.x;
                }
                continue;
            }
            let Ok(mut material) = meshes.get_mut(entity) else {
                continue;
            };
            let id = material.0.id();
            if mirrored {
                if cache.originals.contains_key(&id) {
                    continue;
                }
                let copy = match cache.copies.get(&id) {
                    Some(copy) => copy.clone(),
                    None => {
                        // Not loaded yet (a glTF material still streaming
                        // in): try again next frame.
                        let Some(source) = materials.get(id) else {
                            continue;
                        };
                        let mut flipped = source.clone();
                        flipped.cull_mode = None;
                        let copy = materials.add(flipped);
                        cache.copies.insert(id, copy.clone());
                        cache.originals.insert(copy.id(), material.0.clone());
                        copy
                    }
                };
                material.0 = copy;
            } else if let Some(original) = cache.originals.get(&id) {
                material.0 = original.clone();
            }
        }
    }
}

#[cfg(test)]
#[path = "mirror.test.rs"]
mod tests;
