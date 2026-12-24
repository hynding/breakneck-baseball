//! Game camera.
//!
//! Two modes, toggled with **C** (or the controller's Select/Back button):
//!
//! - **Broadcast** (default): the duel framing for the pitch, then a shot
//!   list that *cuts* between one-subject shots while the ball is live —
//!   ball-follow, fielder cam, base cam ([`Shot`]). Each shot's framing is
//!   a [`ShotSpec`] and each change of shot a [`Transition`], both in the
//!   pure shot catalog (`shots.rs`); the rig (`rigs.rs`) only applies them.
//! - **Orbit**: the free stadium camera (WASD / arrows to orbit, Q/E or wheel to
//!   zoom, R to reset) for looking around.
//!
//! How the broadcast mode covers a game is the player's CAMERA STYLE
//! (`settings::CameraStyle`). **Standard** (the default) is the genre's
//! common practice: the pitch from the lone human's side (behind the
//! pitcher when they pitch, [`DuelViewChoice`]), then one continuous high
//! camera behind home for the whole live play ([`Shot::Tracking`]).
//! **Cinematic** is the cut-based shot list described above.
//!
//! While broadcast holds the duel (pitch/swing) framing, **V** cycles through
//! four [`DuelView`]s (the default batting view from behind the box, the
//! catcher POV, behind-the-pitcher, and the elevated broadcast plate shot).
//! Whichever of the catcher/plate
//! umpire sits right in front of the lens for the active view is hidden for
//! the duration ([`rigs::hide_occluders`]) — a body brushing the glass, not a
//! full occlusion raycast, so the far-off behind-pitcher and broadcast-plate
//! eyes never trigger it even though those two stand technically "between"
//! eye and target.

use bevy::prelude::*;

use crate::game::input::{AimMirror, Controllers, InputSource};
use crate::game::settings::{CameraStyle, Settings};
use crate::game::variant::FieldSpec;
use crate::game::{GameState, ScoreBoard};

mod framing;
mod rigs;
pub mod sequence;
mod shots;
mod title;

pub use framing::{
    aspect_safe_duel_vfov, brushes_lens, framed_height_fraction, framed_ndc_x, framed_ndc_y,
    occludes,
};
pub use rigs::{BroadcastRig, OrbitState};
pub use shots::{Shot, ShotSpec, Transition};

use rigs::{
    CameraKick, broadcast_camera, decay_kick, hide_occluders, kick_on_hit, kick_on_wall_bang,
    orbit_camera, zoom_camera,
};

// ── Mode ──────────────────────────────────────────────────────────────────────

#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraMode {
    #[default]
    Broadcast,
    Orbit,
}

fn is_broadcast(mode: Res<CameraMode>) -> bool {
    *mode == CameraMode::Broadcast
}
fn is_orbit(mode: Res<CameraMode>) -> bool {
    *mode == CameraMode::Orbit
}

// ── Duel view ─────────────────────────────────────────────────────────────────

/// The active at-bat framing during the pitch/swing duel, cycled with **V**.
/// Post-contact camera behaviour (the plate hold, then the ball chase) is
/// unaffected — this only picks the framing `rigs::broadcast_camera` reads
/// while the duel phases (`PrePitch`/`WindUp`/`Pitch`) are in effect.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum DuelView {
    /// The catcher's own point of view (Task 12): the lens sits just past
    /// his crouched head, so he — and the plate umpire behind him — never
    /// render, no occlusion check needed. Was the default until TODO 100:
    /// under a metre from the batter the swing crosses the frame in a few
    /// frames and the ball flies *into* the lens, which made a hit or miss
    /// unreadable.
    CatcherPov,
    /// Behind and above the mound, looking out at the batter — the
    /// reference "pitcher cam": the catcher and plate umpire are meant to
    /// stay in frame here.
    BehindPitcher,
    /// The default (TODO 100): the reference batting shot from 2 m behind
    /// the plate at the batter's chest height — his whole body on the
    /// screen-left third, the zone at centre, the pitcher above it — so the
    /// ball grows toward the lens and the full bat arc is visible beside
    /// its path. The catcher sits in the sightline and is auto-hidden; the
    /// umpire is behind the eye. Framing in `FieldSpec::batting_zoom_eye`.
    #[default]
    BattingZoom,
    /// The elevated behind-home broadcast shot (reuses the wide framing).
    BroadcastPlate,
}

impl DuelView {
    /// The next view in the cycle (wraps).
    fn next(self) -> DuelView {
        match self {
            DuelView::BattingZoom => DuelView::CatcherPov,
            DuelView::CatcherPov => DuelView::BehindPitcher,
            DuelView::BehindPitcher => DuelView::BroadcastPlate,
            DuelView::BroadcastPlate => DuelView::BattingZoom,
        }
    }

    /// This view's eye, look-at target, and vertical FOV for the given park
    /// and camera `aspect` ratio (width / height).
    /// Right-handed; the live camera passes the batter's side to
    /// [`Self::nudged_framing`].
    #[cfg(test)]
    fn framing(self, field: &FieldSpec, aspect: f32) -> (Vec3, Vec3, f32) {
        self.nudged_framing(field, aspect, 0.0, 1.0)
    }

    /// [`Self::framing`] with the DUEL VIEW FOV setting's `nudge` (radians)
    /// added to the authored lens *before* the narrow-aspect correction, so
    /// a nudge on a portrait phone widens or tightens the corrected shot
    /// rather than clamping it back below what the aspect needs.
    ///
    /// `side` is the batter's (`Bats::mirror`: 1 right-handed, −1 left): the
    /// two plate views are authored around the right-hander's box, so a
    /// lefty gets them mirrored across the plate. The pitcher cam and the
    /// broadcast view belong to the pitcher and the park, not the batter.
    fn nudged_framing(
        self,
        field: &FieldSpec,
        aspect: f32,
        nudge: f32,
        side: f32,
    ) -> (Vec3, Vec3, f32) {
        let n = |fov| shots::nudged_fov(fov, nudge);
        let m = |v: Vec3| shots::batter_side(v, side);
        match self {
            DuelView::CatcherPov => (
                m(field.duel_eye),
                m(field.duel_target),
                aspect_safe_duel_vfov(n(DUEL_FOV), aspect),
            ),
            // Aspect-corrected like the batting view: on a narrow screen
            // the long lens widens rather than crop the batter and zone.
            DuelView::BehindPitcher => (
                field.behind_pitcher_eye,
                field.behind_pitcher_target,
                aspect_safe_duel_vfov(n(BEHIND_PITCHER_FOV), aspect),
            ),
            // The same aspect correction as the catcher POV: this is the
            // tight default shot now, and a narrow viewport must widen
            // rather than crop the batter off the left edge.
            DuelView::BattingZoom => (
                m(field.batting_zoom_eye),
                m(field.batting_zoom_target),
                aspect_safe_duel_vfov(n(BATTING_ZOOM_FOV), aspect),
            ),
            DuelView::BroadcastPlate => (
                field.broadcast_eye,
                field.broadcast_target,
                n(BROADCAST_FOV),
            ),
        }
    }
}

/// The duel view the player picked for each side of the ball. **V**
/// cycles the one in use, and [`DuelView`] is set from it every frame.
/// Under the Standard camera style a lone human who is pitching sees the
/// `pitching` pick (behind the pitcher by default, The Show's default
/// pitching camera and Super Mega Baseball's); everyone else, and every
/// at-bat under Cinematic, sees `batting`. Two humans share the batting
/// view, as both reference games do on one screen: the hitter has to read
/// the pitch, and the pitcher can aim from it.
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug)]
pub struct DuelViewChoice {
    pub batting: DuelView,
    pub pitching: DuelView,
}

impl Default for DuelViewChoice {
    fn default() -> Self {
        Self {
            batting: DuelView::default(),
            pitching: DuelView::BehindPitcher,
        }
    }
}

/// Whether the duel is seen from the pitching side: Standard style, and the
/// only human on the field is the one in the field.
pub fn pitching_side(style: CameraStyle, fielding: InputSource, batting: InputSource) -> bool {
    style == CameraStyle::Standard && fielding != InputSource::Cpu && batting == InputSource::Cpu
}

fn camera_style(settings: Option<&Settings>) -> CameraStyle {
    settings.map_or_else(CameraStyle::default, |s| s.camera_style)
}

/// Sets [`DuelView`] from the side of the ball the player is on, and lets
/// **V** cycle that side's pick.
fn toggle_duel_view(
    keyboard: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<Settings>>,
    controllers: Res<Controllers>,
    score: Res<ScoreBoard>,
    mut choice: ResMut<DuelViewChoice>,
    mut view: ResMut<DuelView>,
) {
    let pitching = pitching_side(
        camera_style(settings.as_deref()),
        controllers.source(score.fielding_team()),
        controllers.source(score.batting_team()),
    );
    let pick = if pitching {
        &mut choice.pitching
    } else {
        &mut choice.batting
    };
    if keyboard.just_pressed(KeyCode::KeyV) {
        *pick = pick.next();
    }
    let want = *pick;
    view.set_if_neq(want);
}

/// Mirrors device left/right while the lens looks back at the plate (see
/// [`AimMirror`]): in the behind-pitcher duel view, screen-right is world
/// +x, the opposite of every other shot.
fn mirror_aim(
    state: Res<State<GameState>>,
    mode: Res<CameraMode>,
    rig: Res<BroadcastRig>,
    mut mirror: ResMut<AimMirror>,
) {
    let looking_home = matches!(state.get(), GameState::Playing | GameState::Paused)
        && *mode == CameraMode::Broadcast
        && rig.shot() == Some(Shot::Duel(DuelView::BehindPitcher));
    mirror.set_if_neq(AimMirror(looking_home));
}

/// Fallback broadcast framing used before a field is chosen (initial camera
/// spawn); once a game is running the framing comes from the [`FieldSpec`].
const BROADCAST_HOME_TARGET: Vec3 = Vec3::new(0.0, 1.2, 9.0);
const BROADCAST_EYE: Vec3 = Vec3::new(0.0, 13.0, -21.0);

/// Seconds after contact before the camera cuts from the plate to the ball
/// — just the crack and the bat coming through, per the reference footage
/// (a cut within a quarter second; docs/agent/SMB3-REFERENCE-NOTES.md
/// §2.5). `runner::RUN_OUT_DELAY` matches it so the batter is never seen
/// swapped for his run-out stand-in in this frame.
const BALL_FOLLOW_DELAY: f32 = 0.25;

/// Vertical FOV used everywhere except the duel (unchanged from the single
/// FOV this camera used to run at everywhere).
const BROADCAST_FOV: f32 = std::f32::consts::FRAC_PI_3;

/// Vertical FOV during the duel — *wider* than the broadcast framing, not
/// narrower. Sitting the eye just past the catcher's crouched head (so no
/// part of him renders) puts the batter, off to the side at x≈0.7-1.1,
/// less than a metre from the lens; at that range `BROADCAST_FOV` clips his
/// far edge. Opening the lens up keeps him fully in frame while the zone
/// box — close enough now to fill a quarter of the screen width — still
/// reads far more prominent than the old far-back framing ever did, since
/// its screen size comes from eye proximity, not FOV.
const DUEL_FOV: f32 = 80.0_f32.to_radians();

/// The aspect ratio `DUEL_FOV` was tuned and validated at (see its doc
/// comment) — a 16:9 window. `framing::aspect_safe_duel_vfov` below treats
/// this as the reference the batter must stay framed at; narrower windows
/// widen the vertical FOV to compensate, wider ones are left alone.
const DUEL_REFERENCE_ASPECT: f32 = 16.0 / 9.0;

/// Vertical FOV for the behind-pitcher view: the long lens of a broadcast
/// pitcher cam. From 23 m back it brings the batter up to about a fifth of
/// the screen height (40° left him an eighth, the pitcher's back filling
/// the frame), with the zone at centre and the pitcher's shoulder low left.
const BEHIND_PITCHER_FOV: f32 = 20.0_f32.to_radians();

/// Vertical FOV for the default batting view: 2 m behind the plate a 60°
/// lens puts the whole batter in frame at ~80% of the screen height while
/// the zone box at centre stays large (the composition the framing test
/// pins). Aspect-corrected like `DUEL_FOV` (see `DuelView::framing`).
const BATTING_ZOOM_FOV: f32 = 60.0_f32.to_radians();

// ── Plugin ────────────────────────────────────────────────────────────────────

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OrbitState>()
            .init_resource::<CameraMode>()
            .init_resource::<DuelView>()
            .init_resource::<DuelViewChoice>()
            .init_resource::<BroadcastRig>()
            .init_resource::<CameraKick>()
            .add_systems(Startup, spawn_camera)
            // The title lap behind the menu, and the spawn pose back on the
            // way out (see `title`).
            .add_systems(
                Update,
                title::fly_title_camera.run_if(in_state(GameState::MainMenu)),
            )
            .add_systems(OnExit(GameState::MainMenu), title::restore_camera)
            .add_systems(
                Update,
                (
                    toggle_camera_mode,
                    // After hotplug rewrites who controls which team.
                    toggle_duel_view.after(crate::game::GameplayOrder::Input),
                    // Kick impulses honour reduce-motion; decay still runs so
                    // any residue drains if the setting flips mid-kick.
                    (kick_on_hit, kick_on_wall_bang).run_if(crate::game::juice::motion_enabled),
                    decay_kick,
                    hide_occluders.after(toggle_duel_view),
                )
                    .run_if(in_state(GameState::Playing)),
            )
            .add_systems(
                Update,
                broadcast_camera
                    // The duel view for this side of the ball is settled.
                    .after(toggle_duel_view)
                    // After the runners and rigs: on the frame a call is
                    // decided the runners are re-pathed, and the runner cam
                    // picks its subject from those paths and this frame's
                    // positions.
                    .after(crate::game::GameplayOrder::Rigs)
                    // And after the big-moment cue is written: on the call
                    // frame the sequence's opening shot must be the first.
                    .after(crate::game::replay::BigMomentSystems)
                    .run_if(in_state(GameState::Playing))
                    .run_if(is_broadcast),
            )
            // Every frame, in or out of a game: the mirror must drop the
            // moment play ends, not linger into the next game's first pitch.
            .add_systems(Update, mirror_aim.after(broadcast_camera))
            .add_systems(
                Update,
                (orbit_camera, zoom_camera)
                    .run_if(in_state(GameState::Playing))
                    .run_if(is_orbit),
            );
    }
}

// ── Startup ───────────────────────────────────────────────────────────────────

/// The persistent gameplay camera spawned at `Startup` — as opposed to the
/// dev Creator's preview camera or `game::quality`'s upscale camera.
#[derive(Component)]
pub struct MainCamera;

fn spawn_camera(mut commands: Commands) {
    // MSAA isn't chosen here: `game::quality` sets it from the graphics
    // quality tier before the camera's first extract, and keeps it in sync.
    commands.spawn((
        Camera3d::default(),
        MainCamera,
        Transform::from_translation(BROADCAST_EYE).looking_at(BROADCAST_HOME_TARGET, Vec3::Y),
        Projection::Perspective(PerspectiveProjection {
            fov: BROADCAST_FOV,
            ..default()
        }),
    ));
}

// ── Mode toggle ───────────────────────────────────────────────────────────────

fn toggle_camera_mode(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut mode: ResMut<CameraMode>,
) {
    let toggled = keyboard.just_pressed(KeyCode::KeyC)
        || pads.iter().any(|p| p.just_pressed(GamepadButton::Select));
    if toggled {
        *mode = match *mode {
            CameraMode::Broadcast => CameraMode::Orbit,
            CameraMode::Orbit => CameraMode::Broadcast,
        };
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
