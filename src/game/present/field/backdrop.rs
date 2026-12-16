//! The title backdrop: the ballpark the menu sits over.
//!
//! The main menu used to cover an empty scene with an opaque card. Now the
//! park the menu has picked is built behind it, lit for the chosen time of
//! day and weather, while `camera::title` circles it — the live-stadium
//! title screen a console sports game opens on.
//!
//! The backdrop is the same scene a game spawns (`spawn_field`,
//! `spawn_bowl`), tagged [`GameplayEntity`](crate::game::GameplayEntity) as
//! always, so the teardown is the one every game already uses: leaving the
//! menu despawns it (`GamePlugin`'s `OnExit(MainMenu)` cleanup) *before*
//! `game_start()` spawns the game's own copy, and nothing in a game can tell
//! a backdrop was ever there.
//!
//! Cycling a menu option the scene shows (field, fences, weather, time of
//! day, theme) rebuilds it once the choice has settled for
//! [`REBUILD_SETTLE_SECS`], so flicking through the fields builds one park,
//! not every park on the way.

use bevy::prelude::*;

use crate::game::settings::Settings;
use crate::game::variant::FieldSpec;
use crate::game::{GameConfig, GameState, GameplayEntity};

/// How long a changed choice must hold before the backdrop is rebuilt
/// (real seconds).
pub const REBUILD_SETTLE_SECS: f32 = 0.35;

/// What the backdrop shows: every menu choice the scene depends on.
type BackdropKey = [&'static str; 5];

/// The backdrop's state. Public so tests can read what was built.
#[derive(Resource, Default, Debug)]
pub struct MenuBackdrop {
    /// The choices the standing backdrop was built for (`None`: none built).
    built: Option<BackdropKey>,
    /// A changed choice waiting to settle, and when it last changed.
    pending: Option<(BackdropKey, f32)>,
    /// Set for the one frame the rebuild chain runs.
    rebuild: bool,
    /// Backdrops built this session (tests read it).
    pub builds: u32,
}

impl MenuBackdrop {
    /// Whether a backdrop is standing.
    pub fn is_built(&self) -> bool {
        self.built.is_some()
    }
}

/// Insert to keep the menu over an empty scene (no backdrop), as it was
/// before the title screen existed.
#[derive(Resource)]
pub struct BackdropDisabled;

fn key(config: &GameConfig, settings: &Settings) -> BackdropKey {
    [
        config.variant.label(),
        settings.fences.label(),
        settings.weather.label(),
        settings.time_of_day.label(),
        config.theme.label(),
    ]
}

/// Decides, each menu frame, whether the backdrop must be (re)built. The
/// first build is immediate; a change waits [`REBUILD_SETTLE_SECS`]. On a
/// rebuild frame it materializes the menu's park into [`FieldSpec`] the way
/// a launch does, so the spawn chain that follows builds that park.
pub(super) fn plan_backdrop(
    time: Res<Time<Real>>,
    config: Res<GameConfig>,
    settings: Res<Settings>,
    next_state: Res<NextState<GameState>>,
    disabled: Option<Res<BackdropDisabled>>,
    mut backdrop: ResMut<MenuBackdrop>,
    mut field: ResMut<FieldSpec>,
) {
    // Leaving this frame: the OnExit teardown would despawn a fresh build
    // straight away.
    if disabled.is_some() || crate::game::transition_pending(&next_state) {
        return;
    }
    let want = key(&config, &settings);
    if backdrop.built == Some(want) {
        backdrop.pending = None;
        return;
    }
    let now = time.elapsed_secs();
    let due = match backdrop.pending {
        _ if backdrop.built.is_none() => true,
        Some((pending, since)) if pending == want => now - since >= REBUILD_SETTLE_SECS,
        _ => {
            backdrop.pending = Some((want, now));
            false
        }
    };
    if !due {
        return;
    }
    *field = settings.fences.apply(config.variant.field());
    backdrop.built = Some(want);
    backdrop.pending = None;
    backdrop.rebuild = true;
    backdrop.builds += 1;
}

/// Run condition for the rebuild chain.
pub(super) fn rebuild_due(backdrop: Res<MenuBackdrop>) -> bool {
    backdrop.rebuild
}

/// First link of the rebuild chain: the old backdrop goes (its despawns
/// apply before the spawns that follow — chained systems flush commands).
pub(super) fn clear_backdrop(mut commands: Commands, scene: Query<Entity, With<GameplayEntity>>) {
    crate::game::despawn_all(&mut commands, &scene);
}

/// Last link of the rebuild chain.
pub(super) fn finish_rebuild(mut backdrop: ResMut<MenuBackdrop>) {
    backdrop.rebuild = false;
}

/// The strike zone is spawned with the field but is gameplay chrome: keep
/// it out of the title shot (`zone::strike_zone_visibility` takes it over
/// in a game, and the zone is respawned then anyway).
pub(super) fn hide_zone_on_menu(
    mut zones: Query<
        &mut Visibility,
        (
            With<super::StrikeZoneOverlay>,
            Added<super::StrikeZoneOverlay>,
        ),
    >,
) {
    for mut visibility in &mut zones {
        *visibility = Visibility::Hidden;
    }
}

/// Menu entry: whatever stood before (a game's scene) is gone by now, so
/// the next menu frame builds afresh.
pub(super) fn forget_backdrop(mut backdrop: ResMut<MenuBackdrop>) {
    backdrop.built = None;
    backdrop.pending = None;
    backdrop.rebuild = false;
}
