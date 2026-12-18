//! Stadium and front-yard scenery: ground layers, foul poles, the outfield
//! wall, and lighting.

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::game::GameplayEntity;
use crate::game::park::Prop;
use crate::game::rules;
use crate::game::theme::FieldTheme;
use crate::game::variant::FieldSpec;

use super::{FieldSurfaces, HALF_DIAGONAL};

/// Ground-plane thickness for the static field collider.
const GROUND_HALF_DEPTH: f32 = 0.1;

/// The flat ground slab every scenery stands on (static collider for the
/// ball), dressed in the tiled mown-grass texture.
fn spawn_ground_slab(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    surfaces: &FieldSurfaces,
) {
    let half_size = 150.0_f32;
    commands
        .spawn((
            super::GroundPlane,
            GameplayEntity,
            // Its top face at y = 0; on tiers with surface colour, a gridded top
            // that varies in shade instead (the collider is the same slab).
            Mesh3d(if surfaces.varied {
                surfaces.mesh(
                    meshes,
                    super::surface::varied_ground_mesh(half_size)
                        .translated_by(Vec3::Y * GROUND_HALF_DEPTH),
                )
            } else {
                surfaces.mesh(
                    meshes,
                    Cuboid::new(half_size * 2.0, GROUND_HALF_DEPTH * 2.0, half_size * 2.0),
                )
            }),
            // ~48 tiles across 300 m puts the mow stripes at ~0.8 m each.
            MeshMaterial3d(surfaces.grass(materials, 48.0)),
            Transform::from_xyz(0.0, -GROUND_HALF_DEPTH, 0.0),
            RigidBody::Fixed,
            Collider::cuboid(half_size, GROUND_HALF_DEPTH, half_size),
        ))
        // The flat ground has nothing to shade; with the gridded top, keep it
        // out of the shadow pass.
        .insert_if(bevy::light::NotShadowCaster, || surfaces.varied);
}

// ── Stadium scenery ───────────────────────────────────────────────────────────
/// The playing surface, layered per docs/BASEBALL.md's groundskeeping notes:
/// striped outfield grass, a dirt basepath diamond with a grass infield
/// inside it, and the 13 ft dirt cutouts at the bags and around home plate.
pub(super) fn spawn_stadium_ground(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    surfaces: &FieldSurfaces,
) {
    spawn_ground_slab(commands, meshes, materials, surfaces);

    let dirt = surfaces.dirt(materials, 8.0);
    // Home, first (world -X), second, third: the cutouts' centres.
    let corners = [
        Vec3::ZERO,
        Vec3::new(-HALF_DIAGONAL, 0.0, HALF_DIAGONAL),
        Vec3::new(0.0, 0.0, HALF_DIAGONAL * 2.0),
        Vec3::new(HALF_DIAGONAL, 0.0, HALF_DIAGONAL),
    ];
    let bases = corners.map(|c| c.xz());
    let wear = |p: Vec2| super::surface::clay_wear(p, &bases, CUTOUT_RADIUS);

    let diamond = Transform {
        translation: Vec3::new(0.0, STADIUM_DIRT_Y, HALF_DIAGONAL),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        ..default()
    };
    // On tiers with surface detail, the clay is drawn as gridded top faces
    // worn down the runners' lanes and round home (`surface::clay_wear`).
    let top = STADIUM_LAYER_HEIGHT / 2.0;
    commands
        .spawn((
            GameplayEntity,
            Mesh3d(if surfaces.worn {
                surfaces.mesh(
                    meshes,
                    super::surface::worn_clay_frame(
                        INFIELD_HALF,
                        BASEPATH_WIDTH,
                        top,
                        &diamond,
                        wear,
                    ),
                )
            } else {
                surfaces.mesh(
                    meshes,
                    Cuboid::new(INFIELD_HALF * 2.0, STADIUM_LAYER_HEIGHT, INFIELD_HALF * 2.0),
                )
            }),
            MeshMaterial3d(dirt.clone()),
            diamond,
        ))
        .insert_if(bevy::light::NotShadowCaster, || surfaces.worn);

    // Rounded dirt cutouts at the corner bags (the ~13 ft sliding pits) and
    // the home-plate circle.
    let cutout = surfaces.mesh(meshes, Cylinder::new(CUTOUT_RADIUS, STADIUM_LAYER_HEIGHT));
    for corner in corners {
        let at = Transform::from_translation(corner + Vec3::Y * STADIUM_CUTOUT_Y);
        // Every cutout carries the wear, so the lanes run on into the bags'
        // pits and fade there rather than stopping at their edge.
        let mesh = if surfaces.worn {
            surfaces.mesh(
                meshes,
                super::surface::worn_clay_disc(CUTOUT_RADIUS, top, &at, wear),
            )
        } else {
            cutout.clone()
        };
        commands
            .spawn((
                GameplayEntity,
                Mesh3d(mesh),
                MeshMaterial3d(dirt.clone()),
                at,
            ))
            .insert_if(bevy::light::NotShadowCaster, || surfaces.worn);
    }

    // The grass interior of the diamond: dirt shows only as the basepath
    // band around it (plus the mound and cutouts layered above).
    let inner_half = INFIELD_HALF - BASEPATH_WIDTH;
    commands.spawn((
        GameplayEntity,
        Mesh3d(surfaces.mesh(
            meshes,
            Cuboid::new(inner_half * 2.0, STADIUM_LAYER_HEIGHT, inner_half * 2.0),
        )),
        MeshMaterial3d(surfaces.grass(materials, 5.0)),
        Transform {
            translation: Vec3::new(0.0, STADIUM_GRASS_INTERIOR_Y, HALF_DIAGONAL),
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            ..default()
        },
    ));
}

/// Half-size of the infield-dirt square *before* the 45° rotation
/// `spawn_stadium_ground` applies to turn it into the basepath diamond.
///
/// A square of half-size `H` has its corners at distance `H * √2` from its
/// centre; for the rotated diamond's corners to land exactly on home plate
/// and the three bases (each `HALF_DIAGONAL` from the diamond's centre — see
/// `spawn_bases`/`variant.rs`'s `base_positions`, per docs/BASEBALL.md) we
/// need `H * √2 == HALF_DIAGONAL`, i.e. `H == BASE_DISTANCE / 2`. This used
/// to be `BASE_DISTANCE / √2` (√2 too big), which overshot the bases by
/// ~40% and stranded the bags inside the "grass interior" square instead of
/// on the dirt basepath band — regression-tested by
/// `tests::infield_diamond_corners_align_with_bases`, which reads this
/// const directly.
const INFIELD_HALF: f32 = super::BASE_DISTANCE / 2.0;

/// Dirt-cutout radius at each bag and around home (~13 ft, docs/BASEBALL.md).
pub(super) const CUTOUT_RADIUS: f32 = 3.96;
/// Width of the dirt basepath band framing the grass infield.
const BASEPATH_WIDTH: f32 = 4.0;

/// Full mesh height shared by every thin layered surface
/// `spawn_stadium_ground` stacks over the ground slab (dirt basepath diamond,
/// cutout circles, grass interior) — named so the chalk layer below can
/// compute each one's top face (`translation_y + height / 2`) instead of
/// re-deriving it from a duplicated literal.
const STADIUM_LAYER_HEIGHT: f32 = 0.001;
/// Dirt basepath diamond's y (lowest of the three layers).
const STADIUM_DIRT_Y: f32 = 0.001;
/// Dirt cutout circles' y — one layer above the basepath diamond so the bags
/// and home plate read as distinct dirt patches rather than fighting it.
const STADIUM_CUTOUT_Y: f32 = 0.0016;
/// Grass interior's y — the topmost of the three, so it reads over the dirt
/// diamond beneath it.
const STADIUM_GRASS_INTERIOR_Y: f32 = 0.0022;
/// Top face heights of all three stadium ground layers (`translation_y +
/// height / 2`), read directly by the chalk-clearance test below.
///
/// Test-only: production only needs the front yard's (taller) topmost decal
/// to size `CHALK_Y` (see its doc comment), but the test checks every layer
/// in both variants individually.
#[cfg(test)]
pub(super) const STADIUM_DIRT_TOP: f32 = STADIUM_DIRT_Y + STADIUM_LAYER_HEIGHT / 2.0;
#[cfg(test)]
pub(super) const STADIUM_CUTOUT_TOP: f32 = STADIUM_CUTOUT_Y + STADIUM_LAYER_HEIGHT / 2.0;
#[cfg(test)]
pub(super) const STADIUM_GRASS_INTERIOR_TOP: f32 =
    STADIUM_GRASS_INTERIOR_Y + STADIUM_LAYER_HEIGHT / 2.0;

// ── Front-yard scenery ────────────────────────────────────────────────────────
/// Full mesh height shared by every flat street/sidewalk/centre-line decal
/// `spawn_front_yard`'s `flat` closure paints — named for the same reason as
/// `STADIUM_LAYER_HEIGHT`: so the chalk layer can prove it clears these top
/// faces too, without re-deriving the height from a duplicated literal.
const STREET_DECAL_HEIGHT: f32 = 0.004;
/// Asphalt and both sidewalks sit at this y.
const STREET_DECAL_Y: f32 = 0.002;
/// The painted centre line sits one layer above the asphalt — the tallest of
/// the front yard's ground decals.
const CENTERLINE_DECAL_Y: f32 = 0.004;
/// Top face heights of the front yard's ground decals, read directly by the
/// chalk-clearance test below.
///
/// `FRONTYARD_STREET_TOP` is test-only (the asphalt/sidewalks aren't the
/// tallest decal, so `CHALK_Y` doesn't need it); `FRONTYARD_CENTERLINE_TOP`
/// *is* production-used, by `CHALK_Y` itself.
#[cfg(test)]
pub(super) const FRONTYARD_STREET_TOP: f32 = STREET_DECAL_Y + STREET_DECAL_HEIGHT / 2.0;
pub(super) const FRONTYARD_CENTERLINE_TOP: f32 = CENTERLINE_DECAL_Y + STREET_DECAL_HEIGHT / 2.0;

/// Suburban lot: the batter hits from the lawn out across the street. All
/// dressing is visual-only (no colliders) so the analytic outcomes and the
/// ball's flight are never blocked; only the ground and the pitching mat are
/// physical.
pub(super) fn spawn_front_yard(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    surfaces: &FieldSurfaces,
    field: &FieldSpec,
) {
    // A well-kept suburban lawn gets the same mow stripes as the stadium.
    spawn_ground_slab(commands, meshes, materials, surfaces);

    // A rubber pitching mat instead of a mound.
    commands.spawn((
        super::PitchersMound,
        GameplayEntity,
        Mesh3d(meshes.add(Cuboid::new(0.8, 0.04, 0.8))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.25, 0.25, 0.28),
            perceptual_roughness: 1.0,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.02, field.pitch_distance),
        RigidBody::Fixed,
        Collider::cuboid(0.4, 0.02, 0.4),
    ));

    let mut flat = |size: Vec2, pos: Vec3, color: Color| {
        commands.spawn((
            GameplayEntity,
            Mesh3d(meshes.add(Cuboid::new(size.x, STREET_DECAL_HEIGHT, size.y))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                perceptual_roughness: 1.0,
                ..default()
            })),
            Transform::from_translation(pos),
        ));
    };

    // The street runs the whole block, flanked by sidewalks — along the
    // park's road when it has one.
    let street_z = field.road.map_or(26.0, |r| r.z);
    let asphalt = Color::srgb(0.32, 0.32, 0.34);
    let concrete = Color::srgb(0.62, 0.62, 0.60);
    flat(
        Vec2::new(300.0, 8.0),
        Vec3::new(0.0, STREET_DECAL_Y, street_z),
        asphalt,
    );
    flat(
        Vec2::new(300.0, 0.3),
        Vec3::new(0.0, CENTERLINE_DECAL_Y, street_z),
        Color::srgb(0.85, 0.75, 0.2), // painted centre line
    );
    flat(
        Vec2::new(300.0, 2.0),
        Vec3::new(0.0, STREET_DECAL_Y, street_z - 5.0),
        concrete,
    );
    flat(
        Vec2::new(300.0, 2.0),
        Vec3::new(0.0, STREET_DECAL_Y, street_z + 5.0),
        concrete,
    );
}

// ── Props ─────────────────────────────────────────────────────────────────────

/// Draws the park file's props (`game::park::Prop`): houses and doors as
/// painted boxes, picket fences, the yard's corner posts, street trees. Their
/// colliders come from their zones (`spawn_zone_colliders`), so nothing here
/// is physical. The stadium has none.
pub(super) fn spawn_props(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    field: &FieldSpec,
) {
    if field.props.is_empty() {
        return;
    }
    let matte = |color: Color| StandardMaterial {
        base_color: color,
        perceptual_roughness: 0.9,
        ..default()
    };
    let white = materials.add(matte(Color::srgb(0.93, 0.93, 0.89)));
    let picket_mesh = meshes.add(Cuboid::new(0.08, 1.0, 0.04));
    let trunk_mesh = meshes.add(Cylinder::new(0.25, 3.0));
    let canopy_mesh = meshes.add(Sphere::new(2.4).mesh().ico(2).expect("ico 2 is valid"));
    let trunk_mat = materials.add(matte(Color::srgb(0.33, 0.24, 0.16)));
    let canopy_mat = materials.add(matte(Color::srgb(0.16, 0.38, 0.14)));
    for prop in &field.props {
        match prop {
            Prop::Block {
                at, size, color, ..
            } => {
                commands.spawn((
                    GameplayEntity,
                    Mesh3d(meshes.add(Cuboid::new(size.x, size.y, size.z))),
                    MeshMaterial3d(materials.add(matte(Color::srgb(color.0, color.1, color.2)))),
                    Transform::from_translation(*at + Vec3::Y * size.y / 2.0),
                ));
            }
            Prop::PicketFence {
                from, to, height, ..
            } => {
                let run = *to - *from;
                let len = run.length();
                let yaw = (-run.y).atan2(run.x);
                let mid = (*from + *to) / 2.0;
                // Two rails along the run, one picket every 0.3 m.
                for y in [0.35, 0.8] {
                    commands.spawn((
                        GameplayEntity,
                        Mesh3d(meshes.add(Cuboid::new(len, 0.06, 0.04))),
                        MeshMaterial3d(white.clone()),
                        Transform::from_xyz(mid.x, y * height, mid.y)
                            .with_rotation(Quat::from_rotation_y(yaw)),
                    ));
                }
                let pickets = (len / 0.3).floor().max(1.0) as usize;
                for i in 0..=pickets {
                    let p = *from + run * (i as f32 / pickets as f32);
                    commands.spawn((
                        GameplayEntity,
                        Mesh3d(picket_mesh.clone()),
                        MeshMaterial3d(white.clone()),
                        Transform::from_xyz(p.x, height / 2.0, p.y)
                            .with_rotation(Quat::from_rotation_y(yaw))
                            .with_scale(Vec3::new(1.0, *height, 1.0)),
                    ));
                }
            }
            Prop::Post { at, height, .. } => {
                let w = crate::game::park::POST_HALF_WIDTH * 2.0;
                commands.spawn((
                    GameplayEntity,
                    Mesh3d(meshes.add(Cuboid::new(w, *height, w))),
                    MeshMaterial3d(white.clone()),
                    Transform::from_xyz(at.x, height / 2.0, at.y),
                ));
                // A cap a touch wider, so a post reads as a base from afar.
                commands.spawn((
                    GameplayEntity,
                    Mesh3d(meshes.add(Cuboid::new(w * 1.6, 0.06, w * 1.6))),
                    MeshMaterial3d(white.clone()),
                    Transform::from_xyz(at.x, height + 0.03, at.y),
                ));
            }
            Prop::Tree { at, scale } => {
                commands.spawn((
                    GameplayEntity,
                    Mesh3d(trunk_mesh.clone()),
                    MeshMaterial3d(trunk_mat.clone()),
                    Transform::from_xyz(at.x, 1.5 * scale, at.y).with_scale(Vec3::splat(*scale)),
                ));
                commands.spawn((
                    GameplayEntity,
                    Mesh3d(canopy_mesh.clone()),
                    MeshMaterial3d(canopy_mat.clone()),
                    Transform::from_xyz(at.x, 4.6 * scale, at.y).with_scale(Vec3::new(
                        *scale,
                        scale * 0.85,
                        *scale,
                    )),
                ));
            }
        }
    }
}

// ── Foul poles ────────────────────────────────────────────────────────────────
/// Height of a foul pole (m).
const FOUL_POLE_HEIGHT: f32 = 15.0;

/// Where each foul pole stands: on the rules fence where it meets each foul
/// line, so it rises from the end of the wall in front of the stands. Pure,
/// pinned by the bowl tests.
pub(super) fn foul_pole_spots(field: &FieldSpec) -> [Vec3; 2] {
    [-1.0_f32, 1.0].map(|sign| {
        let theta = sign * field.fair_half_angle;
        let dir = Vec3::new(theta.sin(), 0.0, theta.cos());
        dir * rules::fence_at(dir, field)
    })
}

/// Gold foul poles at the ends of the wall. Visual only: a home run is
/// ruled at contact and a pole carom would only confuse the flight, so
/// they carry no collider.
pub(super) fn spawn_foul_poles(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    field: &FieldSpec,
) {
    let pole_material = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.84, 0.0), // gold
        metallic: 0.8,
        perceptual_roughness: 0.2,
        ..default()
    });
    let pole = meshes.add(Cylinder::new(0.12, FOUL_POLE_HEIGHT));
    let flags = super::flags::FlagKit::new(meshes, materials);
    for (i, spot) in foul_pole_spots(field).into_iter().enumerate() {
        flags.spawn_flag(commands, spot + Vec3::Y * FOUL_POLE_HEIGHT, i as f32 * 2.1);
        commands.spawn((
            super::FoulPole,
            GameplayEntity,
            Mesh3d(pole.clone()),
            MeshMaterial3d(pole_material.clone()),
            Transform::from_translation(spot + Vec3::Y * (FOUL_POLE_HEIGHT / 2.0)),
        ));
    }
}

// ── Outfield wall ─────────────────────────────────────────────────────────────
/// Height of the outfield wall (m).
pub const WALL_HEIGHT: f32 = 3.0;

/// A curved wall of flat panels spanning the fair-territory arc, standing
/// exactly on the spec's home-run fence ([`rules::fence_at`] interpolates the
/// foul-line distance out to straightaway centre). Each panel is a fixed
/// collider, so live balls carom off it — a ball ruled a home run at contact
/// clears it in the air, and everything else plays off the wall.
pub(super) fn spawn_outfield_wall(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    field: &FieldSpec,
) {
    let wall_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.13, 0.30, 0.55), // padded outfield-wall blue
        perceptual_roughness: 0.9,
        // A little self-illumination so the shadowed side still reads as a wall
        // rather than a black void.
        emissive: LinearRgba::rgb(0.02, 0.05, 0.10),
        ..default()
    });

    let thickness = 0.4_f32;
    let panels = 24;
    let span = field.fair_half_angle * 2.0;
    // A point on the rules fence at angle `theta` off the centre-field axis.
    let fence_point = |theta: f32| {
        let dir = Vec3::new(theta.sin(), 0.0, theta.cos());
        dir * rules::fence_at(dir, field)
    };

    // The wall is the polyline through the fence points: each panel is the
    // chord between neighbours, so visual, physical, and home-run fences are
    // one and the same surface.
    for i in 0..panels {
        let t0 = -span / 2.0 + span * i as f32 / panels as f32;
        let t1 = -span / 2.0 + span * (i + 1) as f32 / panels as f32;
        let (p0, p1) = (fence_point(t0), fence_point(t1));
        let mid = (p0 + p1) / 2.0 + Vec3::Y * (WALL_HEIGHT / 2.0);
        let chord = p1 - p0;
        // Slightly over the chord so neighbouring panels overlap (no gaps).
        let width = chord.length() * 1.02;
        // Yaw that maps the panel's local +X onto the chord direction.
        let yaw = (-chord.z).atan2(chord.x);

        commands.spawn((
            super::OutfieldWall,
            GameplayEntity,
            Mesh3d(meshes.add(Cuboid::new(width, WALL_HEIGHT, thickness))),
            MeshMaterial3d(wall_material.clone()),
            Transform {
                translation: mid,
                rotation: Quat::from_rotation_y(yaw),
                ..default()
            },
            RigidBody::Fixed,
            Collider::cuboid(width / 2.0, WALL_HEIGHT / 2.0, thickness / 2.0),
            // Matches the ball's own restitution so its Min combine rule
            // keeps a lively carom instead of a dead drop.
            Restitution {
                coefficient: 0.55,
                combine_rule: CoefficientCombineRule::Min,
            },
        ));
    }
}

// ── Park zones ────────────────────────────────────────────────────────────────

/// A fixed collider for every solid zone in the park (`game::park`) — the
/// front yard's houses and hedges — so the live ball caroms off what the
/// zones say it hits. Invisible: the scenery draws the shapes. Same carom
/// as the outfield wall.
pub(super) fn spawn_zone_colliders(commands: &mut Commands, field: &FieldSpec) {
    for zone in field.zones.iter().filter(|z| z.solid) {
        let c = zone.centroid();
        let mid_y = (zone.y_min + zone.y_max) / 2.0;
        let half_h = (zone.y_max - zone.y_min) / 2.0;
        let points: Vec<Vec3> = zone
            .footprint
            .iter()
            .flat_map(|p| {
                let (x, z) = (p.x - c.x, p.y - c.y);
                [Vec3::new(x, -half_h, z), Vec3::new(x, half_h, z)]
            })
            .collect();
        let Some(collider) = Collider::convex_hull(&points) else {
            warn!("park zone {:?} has no convex hull; no collider", zone.name);
            continue;
        };
        commands.spawn((
            GameplayEntity,
            Transform::from_xyz(c.x, mid_y, c.y),
            RigidBody::Fixed,
            collider,
            Restitution {
                coefficient: 0.55,
                combine_rule: CoefficientCombineRule::Min,
            },
        ));
    }
}

// ── Lighting ──────────────────────────────────────────────────────────────────
/// Sun illuminance, matched to `GlobalAmbientLight::brightness`'s physical lux-like
/// units (Bevy 0.15; `GlobalAmbientLight::default()` is 80.0, nowhere near a
/// plausible "sun") — `ambient_fraction` below is a fraction of *this*, not
/// an absolute brightness.
const SUN_ILLUMINANCE: f32 = 50_000.0;

/// Sunlight angled to cast shadows, with the azimuth (`yaw`) chosen per
/// scenery and the height (`elevation`) by the time of day, plus an ambient fill so shadows aren't pitch-black. `ambient_fraction`
/// is relative to [`SUN_ILLUMINANCE`] (e.g. 0.25 = a quarter of the sun's
/// illuminance) rather than an absolute brightness — passing a raw lux value
/// here (as opposed to a 0..1-ish fraction) would make every unlit surface
/// render essentially black next to a 50,000 lux sun, which is exactly the
/// regression this constant documents: `GlobalAmbientLight::brightness` changed
/// from a small relative multiplier to absolute lux in Bevy 0.14, and a
/// leftover pre-migration value (~0.25) is indistinguishable from "no
/// ambient at all" at this scale — invisible from a distance, but glaring
/// once the duel camera sits close enough to see a shadowed cube face.
///
/// `lights` is the theme's say: the sun's colour and its fraction of
/// [`SUN_ILLUMINANCE`] (a night game plays under floodlights at about half
/// of noon), and the fill's colour. The fill's *brightness* stays the
/// scenery's fraction of the daylight sun rather than following `sun_scale`,
/// so a dimmer key light reads as a flatter, floodlit park rather than a
/// darker one with the same contrast.
pub(super) fn spawn_lighting(
    commands: &mut Commands,
    yaw: f32,
    elevation: f32,
    ambient_fraction: f32,
    lights: &FieldTheme,
) {
    // The shadow-map budget (`DirectionalLightShadowMap`) is the graphics
    // quality tier's call — `game::quality` owns that resource.
    commands.spawn((
        GameplayEntity,
        DirectionalLight {
            illuminance: SUN_ILLUMINANCE * lights.sun_scale,
            color: lights.sun,
            shadows_enabled: true,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::YXZ, yaw, -elevation, 0.0)),
    ));

    commands.insert_resource(GlobalAmbientLight {
        color: lights.ambient,
        brightness: ambient_fraction * SUN_ILLUMINANCE,
        ..Default::default()
    });
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "stadium.test.rs"]
mod tests;
