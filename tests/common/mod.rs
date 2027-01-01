//! Shared harness for headless end-to-end tests: boots the real app with no
//! window, no winit event loop, and virtual time stepped at 240 Hz, plus a
//! [`DriveGame`] schedule slot for the test's input driver.

use std::time::Duration;

use bevy::app::PluginsState;
use bevy::app::{TaskPoolOptions, TaskPoolPlugin};
use bevy::ecs::schedule::ExecutorKind;
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::settings::{RenderCreation, WgpuSettings};
use bevy::time::TimeUpdateStrategy;
use bevy::winit::WinitPlugin;
use bevy_rapier3d::prelude::{NoUserData, RapierPhysicsPlugin};

use breakneck_baseball::game::GamePlugin;
use breakneck_baseball::game::director::{self, Director, Policy};
use breakneck_baseball::game::settings::BattingStyle;

/// Simulation step: 240 Hz keeps swing-timing windows (~0.12 m of ball travel
/// per frame) tight enough for deterministic scripted contact.
pub const DT: f64 = 1.0 / 240.0;

/// The injection schedule, re-exported from the Director — the game itself
/// now owns the seam (after `PreUpdate`'s input clear, before `Update`), so
/// tests, the autoplay mode, and scripted slots all drive through exactly
/// one mechanism. Test drivers keep registering with
/// `app.add_systems(DriveGame, drive)` unchanged.
pub use breakneck_baseball::game::director::DriveGame;

/// A queued key tap, applied from the [`DriveGame`] schedule. Pressing the
/// `ButtonInput` resource directly from a test body doesn't work: the input
/// plugin's `PreUpdate` clear wipes `just_pressed` before any `Update`
/// system sees it, so taps must be injected after `PreUpdate`.
#[derive(Resource, Default)]
pub struct TapKey(Option<(KeyCode, u8)>);

fn apply_taps(mut tap: ResMut<TapKey>, mut keyboard: ResMut<ButtonInput<KeyCode>>) {
    if let Some((key, frames_left)) = tap.0 {
        if frames_left > 0 {
            keyboard.press(key);
            tap.0 = Some((key, frames_left - 1));
        } else {
            keyboard.release(key);
            tap.0 = None;
        }
    }
}

/// Presses `key` for one frame (release the next) and steps the app past it.
#[allow(dead_code)]
pub fn tap_key(app: &mut App, key: KeyCode) {
    app.world_mut().resource_mut::<TapKey>().0 = Some((key, 1));
    for _ in 0..4 {
        app.update();
    }
}

/// Starts a game from the main menu by tapping `select_key` (**1** = one
/// player vs CPU, **2** = two players) and waits for `GameState::Playing`.
#[allow(dead_code)]
pub fn start_game(app: &mut App, select_key: KeyCode) {
    use breakneck_baseball::game::GameState;
    tap_key(app, select_key);
    let started = run_until(app, 2_000, |app| {
        *app.world()
            .resource::<bevy::prelude::State<GameState>>()
            .get()
            == GameState::Playing
    });
    assert!(started.is_some(), "menu never started the game");
}

/// Builds the headless app. Add driver systems to the [`DriveGame`] schedule
/// afterwards: `app.add_systems(DriveGame, drive)`.
#[allow(dead_code)]
pub fn headless_app() -> App {
    headless_app_with(HeadlessConfig::default())
}

/// Like [`headless_app`], but pins **single-threaded, run-to-run deterministic**
/// execution: every schedule runs on one thread in a fixed topological order
/// (`ExecutorKind::SingleThreaded`) and the Bevy task pools are capped at one
/// thread. Bevy's default multi-threaded executor resolves ambiguous system
/// orderings by worker-timing — non-reproducible across runs, and (because the
/// tie-break rides type-id hashing) across binary layouts too — which is what
/// made the balance sim's aggregates jitter. This constructor removes that
/// source; the physics step is already single-threaded here (Rapier is built
/// with `simd-stable`, not the rayon `parallel` feature). Opt-in: only the
/// balance sim uses it, so the other e2e harnesses keep the faster default.
#[allow(dead_code)]
pub fn deterministic_headless_app() -> App {
    headless_app_with(HeadlessConfig {
        single_threaded: true,
        ..Default::default()
    })
}

/// Step for [`whole_game_app`]: the balance sim's 1/100 s (`SIM_DT` in
/// `tests/balance_sim.rs`). The shipping game runs at ~60 Hz, so this is still
/// finer than a real player sees, at 2.4x fewer frames than [`DT`].
pub const WHOLE_GAME_DT: f64 = 1.0 / 100.0;

/// The harness for e2e probes that play whole CPU-vs-CPU games and assert on
/// what happens along the way rather than on scripted frame timing: the
/// balance sim's shape. Single-threaded and deterministic (see
/// [`deterministic_headless_app`]), no bone sampling
/// ([`HeadlessConfig::skip_skeletal_sampling`]), and a [`WHOLE_GAME_DT`] step.
///
/// Why: under the default harness a whole game's length is a dice roll (the
/// multi-threaded executor breaks ordering ties differently each run, and a
/// tied one-inning game goes to extras), so `replay::a_cpu_game_with_every_replay_finishes`
/// ran anywhere from 15 to 17+ min and brushed nextest's 20 min kill. On this
/// harness it plays the same game every run, in ~30 s on 4 cores (measured
/// 2027-01-01). A suite that scripts swings against the ball's position at
/// 240 Hz, or asserts on bone poses, must stay on [`headless_app`].
#[allow(dead_code)]
pub fn whole_game_app() -> App {
    let mut app = headless_app_with(HeadlessConfig {
        single_threaded: true,
        skip_skeletal_sampling: true,
        ..Default::default()
    });
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        WHOLE_GAME_DT,
    )));
    app
}

/// [`deterministic_headless_app`] with a custom `tracing` layer installed by
/// `LogPlugin` — the seam the profiling probe uses to time every span.
#[allow(dead_code)]
pub fn deterministic_headless_app_with_log_layer(layer: LogLayerFn) -> App {
    headless_app_with(HeadlessConfig {
        single_threaded: true,
        log_layer: Some(layer),
        ..Default::default()
    })
}

/// A `LogPlugin::custom_layer` hook.
pub type LogLayerFn = fn(&mut App) -> Option<bevy::log::BoxedLayer>;

/// The harness's switches. The named constructors above are the common
/// shapes; [`headless_app_with`] takes the full set.
#[derive(Default, Clone, Copy)]
#[allow(dead_code)]
pub struct HeadlessConfig {
    /// Single-threaded executor + one-thread task pools (see
    /// [`deterministic_headless_app`]).
    pub single_threaded: bool,
    /// A `tracing` layer for `LogPlugin` (the profiling probe).
    pub log_layer: Option<LogLayerFn>,
    /// Strip `AnimatedBy` (0.17's `AnimationTarget::player`) from every bone as rigs spawn, so
    /// `bevy_animation::animate_targets` samples nothing. Worth 16% of the
    /// headless frame (TODO 29 lever 2, `tests/e2e/sim_profile.rs`). Bone
    /// poses are cosmetic — the rules and the Coach read rig *root*
    /// transforms, jerseys and gear find bones by walking `Children` — and
    /// `tests/e2e/skeletal_switch.rs` pins that the inning is frame-identical
    /// with and without it (it took a Rapier sync fix in `GamePlugin` to make
    /// that true). The balance sim uses it; suites that assert on bone poses
    /// must not.
    pub skip_skeletal_sampling: bool,
}

/// Removes `AnimatedBy` from any entity that has one — every frame, so
/// rigs spawned mid-run (a new game in the same app) are covered too.
/// `try_remove`: a bone seen here can be gone by the command flush (a runner
/// despawned recursively, a scene instance landing on a parent that already
/// left), and a plain `remove` on a dead entity is an error the harness
/// turns into a panic.
fn strip_animation_targets(
    mut commands: Commands,
    targets: Query<Entity, With<bevy::animation::AnimatedBy>>,
) {
    for entity in &targets {
        commands
            .entity(entity)
            .try_remove::<bevy::animation::AnimatedBy>();
    }
}

/// Points the settings store at a per-process temp file before
/// `SettingsPlugin` loads it: a headless test must neither read the
/// developer's real settings.json (their volume/batting-style choices would
/// silently steer test behaviour) nor overwrite it when a test mutates
/// `Settings` (the pause board's strike-zone toggle really persists). Default
/// only: a test that set its own `BREAKNECK_SETTINGS_PATH` before booting (the
/// seam e2e_settings reads back through) keeps it. Every headless app calls
/// this; a harness that boots apps on its own threads (the balance sim) calls
/// it first, so the one `set_var` happens before those threads exist.
#[allow(dead_code)]
pub fn isolate_settings_store() {
    if std::env::var_os("BREAKNECK_SETTINGS_PATH").is_none() {
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe {
            std::env::set_var(
                "BREAKNECK_SETTINGS_PATH",
                std::env::temp_dir().join(format!("bb-e2e-settings-{}.json", std::process::id())),
            )
        };
    }
}

/// Builds the headless app from a [`HeadlessConfig`].
#[allow(dead_code)]
pub fn headless_app_with(cfg: HeadlessConfig) -> App {
    build_headless_app(cfg)
}

fn build_headless_app(cfg: HeadlessConfig) -> App {
    let HeadlessConfig {
        single_threaded,
        log_layer,
        skip_skeletal_sampling,
    } = cfg;
    isolate_settings_store();
    let mut app = App::new();
    let default_plugins = DefaultPlugins
        // No window, no winit event loop, and no GPU at all: CI runners
        // have no adapter, so rendering is disabled outright. The
        // finish()/cleanup() below still runs every plugin's late setup
        // (e.g. CapturedScreenshots), which is what the main-app render
        // systems need to no-op safely.
        .set(WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..Default::default()
        })
        .set(RenderPlugin {
            render_creation: RenderCreation::Automatic(WgpuSettings {
                backends: None,
                ..default()
            }),
            ..default()
        })
        .disable::<WinitPlugin>();
    // Deterministic mode caps every Bevy task pool at a single thread, so the
    // (single-threaded) executor below never contends for workers and any
    // schedule that slips through still runs its tasks in a fixed order.
    let default_plugins = if single_threaded {
        default_plugins.set(TaskPoolPlugin {
            task_pool_options: TaskPoolOptions::with_num_threads(1),
        })
    } else {
        default_plugins
    };
    let default_plugins = match log_layer {
        Some(custom_layer) => default_plugins.set(bevy::log::LogPlugin {
            custom_layer,
            ..Default::default()
        }),
        None => default_plugins,
    };
    app.add_plugins(default_plugins)
        .add_plugins((RapierPhysicsPlugin::<NoUserData>::default(), GamePlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            DT,
        )))
        // `juice.rs`'s hit-stop/slow-mo dials `Time<Virtual>`'s relative_speed
        // on every Solid/Perfect ContactEvent. That scaling is NOT bypassed by
        // ManualDuration — bevy_time's time_system still runs
        // update_virtual_time, which multiplies the (manually-fixed) real
        // delta by relative_speed exactly as under automatic real-time — so
        // without this, any scripted swing in these tests that grades
        // Solid/Perfect would genuinely slow the shared virtual clock every
        // other timing-sensitive system reads. This insert is load-bearing,
        // not just belt-and-braces.
        .insert_resource(breakneck_baseball::game::juice::JuiceDisabled)
        // The intro flyover holds the gameplay clock for five real seconds
        // at every game start; tests start games by the hundred. Off by
        // default, the `JuiceDisabled` pattern; `e2e/intro.rs` removes it.
        .insert_resource(breakneck_baseball::game::intro::IntroDisabled)
        // The Coach observes every headless run (default-on in tests): it
        // never mutates gameplay, and any e2e may read its `CoachReport`.
        // `e2e/coach.rs` is the suite that asserts on it.
        .insert_resource(breakneck_baseball::game::coach::CoachEnabled)
        // `player.rs`'s `batter_fidgets` occasionally replaces the batter's
        // held-stance `Playing` with a fidget clip between pitches — real
        // gameplay flavour, but it would perturb any scripted e2e that
        // scripts timing against a known `Playing` clip mid-PrePitch. The
        // `JuiceDisabled` pattern: off by default for every headless test,
        // removed explicitly by the one test that exercises fidgets.
        .insert_resource(breakneck_baseball::game::animation::FidgetsDisabled)
        // No wind: scripted batted balls are aimed at set fielders' spots
        // (see `flow::CalmWind`). The economy sims remove it.
        .insert_resource(breakneck_baseball::game::flow::CalmWind)
        // Mute the harness: `DefaultPlugins` keeps `AudioPlugin` (only
        // window/render/winit are stripped), so at a real volume every
        // headless run plays the synthesized crowd/cracks through the
        // machine's speakers — forty balance-sim games of crowd noise.
        // Overwrites the plugin-loaded settings with clean defaults at
        // volume zero (`apply_volume` mirrors it into `GlobalVolume`).
        .insert_resource(breakneck_baseball::game::settings::Settings {
            volume: 0.0,
            ..Default::default()
        });

    // The DriveGame schedule itself is created by the game's DirectorPlugin;
    // the harness only adds its keyboard-tap injector to it.
    app.init_resource::<TapKey>();
    app.add_systems(DriveGame, apply_taps);
    if skip_skeletal_sampling {
        // `First`: before this frame's `PostUpdate` sampling sees a rig the
        // scene spawner finished last frame.
        app.add_systems(Last, strip_animation_targets);
    }

    // Debug builds carry bevy_egui, whose context bookkeeping wants winit's
    // event-loop proxy. Headless there is none (`WinitPlugin` is disabled
    // above), and Bevy's default handler panics on the missing resource
    // before the first frame (TODO 107). Narrowed, not silenced: see the
    // handler.
    #[cfg(feature = "debug")]
    app.set_error_handler(headless_debug_error_handler);

    // Driving `app.update()` by hand skips what `App::run` would do: wait out
    // async plugin setup (the wgpu adapter request), then run `finish` /
    // `cleanup`, which insert late resources like `CapturedScreenshots`.
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();

    // Force a fixed, single-threaded run order on every schedule now that the
    // full plugin graph (and its state-transition schedules) exists. The
    // multi-threaded executor is the last remaining non-determinism source once
    // the physics step is scalar/SIMD-serial; `SingleThreaded` runs each
    // schedule's systems in its fixed topological order, identical run-to-run.
    if single_threaded {
        for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
            schedule.set_executor_kind(ExecutorKind::SingleThreaded);
        }
    }
    app
}

/// Lets exactly one error through, panicking on everything else like Bevy's
/// default: bevy_egui 0.37's `on_egui_context_added_system` takes a hard
/// `Res<EventLoopProxyWrapper<WakeUp>>`, a resource only `WinitPlugin`
/// creates, and a failed `Res` validation is an error rather than a skip. With
/// no window there is no egui context for that system to register, so skipping
/// it changes nothing. Both the parameter and the system are matched by name,
/// so a different missing resource, or the same one elsewhere, still fails
/// the test loudly.
#[cfg(feature = "debug")]
fn headless_debug_error_handler(
    error: bevy::ecs::error::BevyError,
    ctx: bevy::ecs::error::ErrorContext,
) {
    use bevy::ecs::system::SystemParamValidationError;
    let egui_wants_winit = error
        .downcast_ref::<SystemParamValidationError>()
        .is_some_and(|e| e.param.as_string().contains("EventLoopProxyWrapper"))
        && ctx
            .name()
            .as_string()
            .contains("on_egui_context_added_system");
    if !egui_wants_winit {
        bevy::ecs::error::panic(error, ctx);
    }
}

/// One cell of the control-configuration matrix: who drives each slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum MatrixMode {
    /// P1 scripted, opponent the real CPU AI.
    OnePlayerVsCpu,
    /// Both player slots scripted (two "humans").
    TwoPlayers,
    /// Both slots handed to the CPU AI (attract mode). Batting style is
    /// irrelevant here — the CPU always bats Classic.
    CpuVsCpu,
}

/// Starts a game in the given control configuration and batting style,
/// driving every non-CPU slot with the named director script. This is the
/// harness's matrix seam: any future control mechanism that routes through
/// `Intents`/`SwingCommands` is covered by construction.
#[allow(dead_code)]
pub fn start_matrix_game(app: &mut App, mode: MatrixMode, style: BattingStyle, script: &str) {
    {
        let mut settings = app
            .world_mut()
            .resource_mut::<breakneck_baseball::game::settings::Settings>();
        settings.batting_style = [style, style];
        // Pinned per cell like the style above: the settings store is
        // per-PROCESS, so a cell that persists a scheme (the zone-pad
        // cell) would otherwise leak it into every cell that boots after
        // it in the same test binary — masked today only because a fresh
        // app's `seen` bit is false, and one `mark_seen()` away from an
        // order-dependent cross-test failure.
        settings.touch_scheme = breakneck_baseball::game::settings::TouchScheme::Off;
    }
    let menu_key = match mode {
        MatrixMode::TwoPlayers => KeyCode::Digit2,
        _ => KeyCode::Digit1,
    };
    start_game(app, menu_key);
    let script = director::script(script).expect("unknown director script");
    let director = match mode {
        MatrixMode::OnePlayerVsCpu => Director {
            home: Policy::Scripted(script),
            away: Policy::Cpu,
        },
        MatrixMode::TwoPlayers => Director {
            home: Policy::Scripted(script.clone()),
            away: Policy::Scripted(script),
        },
        MatrixMode::CpuVsCpu => Director {
            home: Policy::Cpu,
            away: Policy::Cpu,
        },
    };
    app.insert_resource(director);
}

/// Steps the app until `done` returns true, up to `max_frames`. Returns the
/// frames consumed, or `None` if the predicate never held.
pub fn run_until(
    app: &mut App,
    max_frames: u64,
    mut done: impl FnMut(&mut App) -> bool,
) -> Option<u64> {
    for frame in 1..=max_frames {
        app.update();
        if done(app) {
            return Some(frame);
        }
    }
    None
}

/// Pins the Cinematic camera style (the cut-based shot list: fielder,
/// runner, base and reaction cams, big-moment sequences), for the suites
/// that pin those shots; the default is Standard.
#[allow(dead_code)]
pub fn cinematic_camera(app: &mut App) {
    app.world_mut()
        .resource_mut::<breakneck_baseball::game::settings::Settings>()
        .camera_style = breakneck_baseball::game::settings::CameraStyle::Cinematic;
}

/// Puts batting-order `slot` (1-based) at the plate for the team batting
/// now, at the first dead ball. Suites whose scripted plays were tuned
/// against a particular hitter pin him with this instead of relying on who
/// leads off: slot 9 is lineup index 0 (the pitcher bats ninth), the
/// hitter who led off before the batting order was fixed.
#[allow(dead_code)]
pub fn put_slot_at_the_plate(app: &mut App, slot: u32) {
    use breakneck_baseball::game::flow::{Phase, Play};
    let dead = run_until(app, 10_000, |app| {
        app.world().resource::<Play>().phase == Phase::PrePitch
    });
    assert!(
        dead.is_some(),
        "never reached a dead ball to set the batter"
    );
    breakneck_baseball::game::scenario::apply_to_world(
        app.world_mut(),
        &breakneck_baseball::game::scenario::Scenario {
            batter_slot: Some(slot),
            ..Default::default()
        },
    )
    .expect("ball is dead at PrePitch");
}
