//! Top-level game module.
//!
//! `GamePlugin` registers every sub-plugin in dependency order and exposes the
//! shared [`GameState`] state machine to all systems.

pub mod core;
pub mod meta;
pub mod model_assets;
pub mod present;
pub mod sim;

pub use self::core::{
    fatigue, highlight, mojo, park, roster, rules, season, theme, variant, weather,
};

/// The Coach facade: the pure expectation checks (`core::coach`) and the
/// sim-side observer that samples the world for them (`sim::coach`) share
/// one canonical import path, the same way a split file's `mod.rs` merges
/// its halves — item paths stay `game::coach::…` whichever side owns them.
pub mod coach {
    pub use super::core::coach::*;
    pub use super::sim::coach::*;
}
pub use self::meta::{appearance, autoplay, gear, input, menu, season_mode, settings, subs, touch};
#[cfg(feature = "debug")]
pub use self::meta::{creator, debug, portraits};
pub use self::present::{
    animation, audio, camera, field, frame_cost, fx, intro, jersey, juice, look, player, quality,
    ragdoll, replay, ui,
};
pub use self::sim::{
    ai, ball, batting, director, fielding, flow, physics_clock, runner, scenario, traffic,
};

use bevy::prelude::*;

use animation::AnimationPlugin;
use appearance::AppearancePlugin;
use audio::SoundPlugin;
use ball::BallPlugin;
use batting::BattingPlugin;
use camera::CameraPlugin;
use field::FieldPlugin;
use fielding::FieldingPlugin;
use flow::FlowPlugin;
use fx::FxPlugin;
use gear::GearPlugin;
use input::InputPlugin;
use jersey::JerseyPlugin;
use juice::JuicePlugin;
use menu::MenuPlugin;
use model_assets::ModelAssetsPlugin;
use player::PlayerPlugin;
use roster::Rosters;
use runner::RunnerPlugin;
use subs::SubsPlugin;
use theme::ThemeId;
use ui::UiPlugin;
use variant::VariantId;

/// The two teams. In 1-player mode the human is always [`Team::Home`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Team {
    Home,
    Away,
}

impl Team {
    /// The opposing team.
    pub fn other(self) -> Team {
        match self {
            Team::Home => Team::Away,
            Team::Away => Team::Home,
        }
    }

    /// HUD/menu label.
    pub fn label(self) -> &'static str {
        match self {
            Team::Home => "HOME",
            Team::Away => "AWAY",
        }
    }
}

/// The rig-dressing/wiring/animation pipeline runs while gameplay OR the
/// dev Creator stage is active — the Creator's honesty property is that
/// the exact same systems dress the preview rig.
pub fn dressing_active(state: Res<State<GameState>>) -> bool {
    #[cfg(feature = "debug")]
    {
        matches!(state.get(), GameState::Playing | GameState::Creator)
    }
    #[cfg(not(feature = "debug"))]
    {
        matches!(state.get(), GameState::Playing)
    }
}

/// The schedule that fires once when a game starts from the menu — the slot
/// for every scene spawn/reset system. Deliberately *not* `OnEnter(Playing)`:
/// resuming from `Paused` re-enters `Playing` and must not respawn anything.
pub(crate) fn game_start() -> OnTransition<GameState> {
    OnTransition {
        exited: GameState::MainMenu,
        entered: GameState::Playing,
    }
}

/// How many humans are playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameMode {
    /// Human = Home, CPU = Away.
    #[default]
    OnePlayer,
    /// Human P1 = Home, human P2 = Away.
    TwoPlayers,
}

/// Chosen game options, set by the menu before entering [`GameState::Playing`].
/// The variant's [`variant::Ruleset`] and [`variant::FieldSpec`] resources are
/// (re)written from `variant` when a game starts; the [`theme::Theme`]
/// resource is rewritten whenever `theme` is cycled on the menu.
#[derive(Resource, Debug)]
pub struct GameConfig {
    pub mode: GameMode,
    pub variant: VariantId,
    pub theme: ThemeId,
    /// Regulation innings for the next game; menu-cycled through
    /// [`variant::INNINGS_OPTIONS`], seeded from the variant's default
    /// whenever the variant changes.
    pub innings: u32,
}

impl Default for GameConfig {
    fn default() -> Self {
        let variant = VariantId::default();
        Self {
            mode: GameMode::default(),
            innings: variant.rules().counts.innings,
            variant,
            theme: ThemeId::default(),
        }
    }
}

/// Global game-state machine.
///
/// Systems that should only run while the game is active use
/// `.run_if(in_state(GameState::Playing))`. Scene spawn/reset systems key on
/// the `MainMenu → Playing` *transition* (not `OnEnter(Playing)`), and
/// teardown on `Playing → GameOver`, so that pausing (`Playing ⇄ Paused`)
/// leaves the whole scene intact.
#[derive(States, Debug, Clone, Eq, PartialEq, Hash, Default)]
pub enum GameState {
    /// The game has not started yet (title screen / menus).
    #[default]
    MainMenu,
    /// Active gameplay.
    Playing,
    /// Stopped between plays — the substitution board (see `subs.rs`).
    Paused,
    /// Inning / game over screen.
    GameOver,
    /// Dev-only player-creation stage (menu → C in debug builds).
    #[cfg(feature = "debug")]
    Creator,
}

/// Runtime counters shared across systems.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct ScoreBoard {
    /// Runs scored by the home team.
    pub home_runs: u32,
    /// Runs scored by the away team.
    pub away_runs: u32,
    /// Current inning (1-indexed).
    pub inning: u32,
    /// `true` = top half, `false` = bottom half.
    pub top_of_inning: bool,
    /// Balls in the current at-bat.
    pub balls: u32,
    /// Strikes in the current at-bat.
    pub strikes: u32,
    /// Outs in the current half-inning.
    pub outs: u32,
}

impl ScoreBoard {
    /// The team currently at bat. Away hits in the top half, Home in the bottom.
    pub fn batting_team(&self) -> Team {
        if self.top_of_inning {
            Team::Away
        } else {
            Team::Home
        }
    }

    /// The team currently in the field.
    pub fn fielding_team(&self) -> Team {
        self.batting_team().other()
    }

    /// Adds `runs` to the batting team's total.
    pub fn add_runs(&mut self, runs: u32) {
        match self.batting_team() {
            Team::Home => self.home_runs += runs,
            Team::Away => self.away_runs += runs,
        }
    }

    /// Resets to the start of a brand-new game.
    pub fn reset(&mut self) {
        *self = ScoreBoard {
            inning: 1,
            top_of_inning: true,
            ..default()
        };
    }
}

/// Marks every entity spawned for active gameplay (field, ball, players, HUD)
/// so the whole scene can be torn down when a game ends and rebuilt on restart.
#[derive(Component)]
pub struct GameplayEntity;

/// The canonical order of the gameplay pipeline within `Update`. Every
/// system whose relative order can change the game trajectory belongs to
/// exactly one of these sets; `GamePlugin` chains them, which is what makes
/// the trajectory independent of the schedule's ambiguity tie-breaks (and
/// so of the binary layout — TODO 58). The order is the same-frame event
/// flow: input routing settles, flow decides (`PhaseSet` lives inside
/// `Flow`), the ball applies flow's pitch/hit events, the defense reacts to
/// the contact, the runners react to the defense's reports, and rig
/// locomotion applies every `MoveIntent` written this frame.
/// `tests/e2e/ambiguity_audit.rs` is the gate that keeps this exhaustive.
#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameplayOrder {
    /// Input routing (gamepad hotplug fallback).
    Input,
    /// The flow chain: CPU intent, batting adapter, phases, resolution.
    Flow,
    /// Ball flight bookkeeping: pitch/hit application, drag/Magnus, walls.
    Ball,
    /// The fielding choreography chain.
    Fielding,
    /// The base-runner choreography chain.
    Runners,
    /// Rig locomotion and clip driving (`animation`).
    Rigs,
}

/// Aggregate plugin that wires every sub-system into the app.
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        // bevy_rapier 0.32's `SyncBackend` set runs before Bevy's transform
        // propagation and calls its own copy of `propagate_parent_transforms`
        // to read fresh `GlobalTransform`s — but not `mark_dirty_trees`, the
        // Bevy 0.16+ step that flags which trees propagation visits. A rig
        // root moved by `locomote` this frame is therefore unflagged when
        // Rapier looks, its kinematic body keeps last frame's pose, and the
        // write-back snaps the root back for one frame. Skeletal sampling
        // hid this (bones dirty every tree every frame); without it fielders
        // break a frame late (TODO 29 lever 2, `tests/e2e/skeletal_switch.rs`).
        // Flagging the trees first makes kinematic rigs follow their
        // transforms the same frame regardless of animation. Idempotent: the
        // second run inside Bevy's own `Propagate` set breaks early on
        // already-flagged trees.
        app.add_systems(
            PostUpdate,
            bevy::transform::systems::mark_dirty_trees
                .before(bevy_rapier3d::plugin::PhysicsSet::SyncBackend),
        );
        app
            // State machine
            .init_state::<GameState>()
            // Shared resources
            .init_resource::<GameConfig>()
            // Variant data defaults to standard baseball; the menu overwrites
            // both resources with the chosen variant before a game starts.
            .insert_resource(VariantId::Standard.rules())
            .insert_resource(VariantId::Standard.field())
            .register_type::<variant::Ruleset>()
            .register_type::<variant::FieldSpec>()
            .configure_sets(
                Update,
                (
                    GameplayOrder::Input,
                    GameplayOrder::Flow,
                    GameplayOrder::Ball,
                    GameplayOrder::Fielding,
                    GameplayOrder::Runners,
                    GameplayOrder::Rigs,
                )
                    .chain(),
            )
            .insert_resource(ThemeId::DaylightClassic.build())
            .insert_resource(ScoreBoard {
                inning: 1,
                top_of_inning: true,
                ..default()
            })
            .init_resource::<Rosters>()
            .init_resource::<scenario::PitchOverride>()
            .add_message::<scenario::ScenarioAppliedEvent>()
            // Sub-plugins (input/menu first so their resources exist for the
            // rest); split across two tuples — `add_plugins` tops out at 15.
            .add_plugins((
                InputPlugin,
                MenuPlugin,
                FieldPlugin,
                BallPlugin,
                ModelAssetsPlugin,
                AppearancePlugin,
                PlayerPlugin,
                AnimationPlugin,
                BattingPlugin,
                FlowPlugin,
                FxPlugin,
                SoundPlugin,
                FieldingPlugin,
                RunnerPlugin,
                CameraPlugin,
            ))
            .add_plugins((
                touch::TouchPlugin,
                UiPlugin,
                JerseyPlugin,
                GearPlugin,
                SubsPlugin,
                settings::SettingsPlugin,
                season_mode::SeasonModePlugin,
                quality::QualityPlugin,
                frame_cost::FrameCostPlugin,
                look::LookPlugin,
                JuicePlugin,
                sim::coach::CoachPlugin,
                sim::director::DirectorPlugin,
                physics_clock::PhysicsClockPlugin,
                replay::ReplayPlugin,
            ))
            .add_plugins((
                intro::IntroPlugin,
                traffic::TrafficPlugin,
                ragdoll::RagdollPlugin,
            ));
        #[cfg(feature = "debug")]
        app.add_plugins((
            debug::DebugPlugin,
            creator::CreatorPlugin,
            portraits::PortraitsPlugin,
        ));
        // NOTE: `autoplay::AutoplayPlugin` (the self-driving attract mode)
        // is deliberately NOT added here — the binary's `main.rs` adds it.
        // Registered in `GamePlugin`, every test harness built from the lib
        // under `--features autoplay` inherited the menu driver and the
        // Startup `Director` insert, which hijacked the harness's own game
        // setup (found via `balance_sim`: a completely different offensive
        // economy under the feature).
        // Console breadcrumbs browser automation watches (always on for the
        // web target — the real-input smoke test needs them on a plain build).
        #[cfg(target_arch = "wasm32")]
        app.add_plugins(autoplay::WebBeaconPlugin);
        app
            // Fresh scoreboard/rosters each time a game starts from the menu;
            // tear the scene down once the game is over. Pausing stays inside
            // Playing ⇄ Paused and touches neither.
            .add_systems(game_start(), reset_scoreboard)
            // The menu's title backdrop (`field::MenuBackdrop`) is a scene
            // of gameplay entities: it goes on the way out, before
            // `game_start()` spawns the game's own (OnExit runs first).
            .add_systems(OnExit(GameState::MainMenu), cleanup_gameplay)
            .add_systems(
                OnTransition {
                    exited: GameState::Playing,
                    entered: GameState::GameOver,
                },
                cleanup_gameplay,
            )
            // The pause board's quit-to-menu path (TODO 65) leaves from
            // `Paused`, skipping the GameOver teardown above — tear down on
            // that exit too or the abandoned game keeps rendering under the
            // menu.
            .add_systems(
                OnTransition {
                    exited: GameState::Paused,
                    entered: GameState::MainMenu,
                },
                cleanup_gameplay,
            );
        // The game now boots to `GameState::MainMenu` (the default) and the menu
        // transitions into `Playing` once a mode is chosen.
    }
}

/// Resets the scoreboard (and both rosters) whenever a new game begins.
fn reset_scoreboard(
    mut score: ResMut<ScoreBoard>,
    mut rosters: ResMut<Rosters>,
    defs: Res<crate::game::appearance::RosterDefs>,
) {
    score.reset();
    *rosters = Rosters::from_defs(&defs);
}

/// Despawns all gameplay entities when leaving `Playing` so a restart rebuilds
/// the scene cleanly (each sub-plugin re-spawns on the next `OnEnter`).
fn cleanup_gameplay(mut commands: Commands, query: Query<Entity, With<GameplayEntity>>) {
    despawn_all(&mut commands, &query);
}

/// The one despawn-by-marker teardown body, shared across the crate so a
/// change to teardown semantics has a single home.
pub(crate) fn despawn_all<T: Component>(commands: &mut Commands, query: &Query<Entity, With<T>>) {
    for entity in query {
        commands.entity(entity).despawn();
    }
}

/// Whether a `GameState` transition was already decided this frame — the
/// "never clobber a decided transition" guard, spelled once. Two shipped
/// bugs came from writers that forgot it (a same-frame double launch; a
/// pause press overriding a confirmed quit), and two hand spellings
/// (`Pending(_)` vs `!Unchanged`) invited a mismatch — every
/// `NextState<GameState>` writer that could race another checks this.
pub(crate) fn transition_pending(next: &NextState<GameState>) -> bool {
    !matches!(next, NextState::Unchanged)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
