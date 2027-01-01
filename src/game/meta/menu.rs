//! Main menu and game-over screens.
//!
//! The menu is a console-style title screen: a side panel over the live park
//! (`field::MenuBackdrop` builds it, `camera::title` flies its lap), with the
//! logo in the display face (`ui::DisplayFont`), the ways to play as large
//! tiles and the options as a compact GAME SETUP list. The real app boots
//! to a "PRESS START" title card first ([`TitleSplash`]).
//!
//! The menu gates entry into [`GameState::Playing`]: the player picks a mode
//! (1 player vs CPU, or 2 players), a field variant (**F**), and a theme
//! (**T**), or **3** starts/continues a short season against the CPU
//! (`season_mode`; **L** sets its length). Styling comes entirely from the active [`Theme`]; cycling either
//! option rebuilds the menu so the new look/labels show immediately.
//!
//! Every line is also a row under a focus cursor ([`MenuCursor`]), so a
//! controller drives the menu the console way: D-pad / stick moves, **A**
//! chooses, Left/Right change an option, **Start** plays, **Select** opens
//! settings and **B** backs out of them. The hints and hotkey labels follow
//! the [`ActiveDevice`], so each player reads only their own controls.

use bevy::color::Alpha;
use bevy::prelude::*;

use crate::game::input::{ActiveDevice, Controllers, StickLatch, assign_controllers, menu_nav};
use crate::game::season_mode::{self, SeasonGame};
use crate::game::settings::{Settings, SettingsOpen};
use crate::game::theme::Theme;
use crate::game::ui::{DisplayFont, KeepAliveUi, OverlayPaint, overlay_root, z};
use crate::game::variant::{self, FieldSpec, Ruleset};
use crate::game::{GameConfig, GameMode, GameState, ScoreBoard};

/// Marker for menu-screen UI so it can be torn down on exit or rebuild.
#[derive(Component)]
struct MenuUi;

/// What tapping (or clicking) a menu line does — every line a hotkey drives
/// is also a [`Button`], so a touchscreen can run the whole menu (the same
/// `Interaction` path serves the mouse for free).
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Start(GameMode),
    /// Start or continue the short season (always one player vs CPU).
    StartSeason,
    Cycle(CycleAction),
    OpenSettings,
}

/// A menu line's position under the focus cursor, stamped in build order —
/// a line added to the menu becomes a cursor stop with no extra wiring.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct MenuRow(usize);

/// Which [`MenuRow`] the controller/keyboard cursor rests on. Kept across
/// rebuilds and games, so after a game **A** replays the mode just played.
#[derive(Resource, Default)]
struct MenuCursor(usize);

/// One cyclable menu option. Separate from [`MenuAction`] so
/// [`apply_cycle`] can match exhaustively — adding an option without wiring
/// its cycle arm is a compile error, not a silently dead tap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CycleAction {
    Field,
    Innings,
    Theme,
    Touch,
    Difficulty,
    SeasonLength,
    Weather,
    Fences,
    TimeOfDay,
}

/// Public handle for the menu's `Update` chain so `SettingsPlugin` can order
/// its own hotkey systems after it: with the menu reading first, a gamepad
/// press that changes whether the settings screen is open is read by
/// exactly one of the two screens in a frame (the ambiguous ordering used
/// to decide that per schedule build).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MenuUpdateSet;

/// The title card ("PRESS START") the app boots to, before the menu.
///
/// Off by default — the lib is every test harness's plugin, and a harness
/// drives the menu straight from boot — and switched on by the real app in
/// `main.rs`. While it is up, the menu's own controls are inert and the
/// first press of anything ([`dismiss_title`]) brings the menu in; the
/// direct launch keys (**1** / **2** / **3**) still start a game from it.
/// Only the boot shows it: coming back from a game lands on the menu.
#[derive(Resource, Debug, Default)]
pub struct TitleSplash {
    pub up: bool,
}

impl TitleSplash {
    /// The title card, up.
    pub fn shown() -> Self {
        Self { up: true }
    }
}

/// Run condition: the title card is not up.
fn title_down(splash: Res<TitleSplash>) -> bool {
    !splash.up
}

/// The title card's pulsing prompt.
#[derive(Component)]
struct PressStartPrompt;

/// The line that shows how many controllers are connected.
#[derive(Component)]
struct ControllerStatus;

/// Marker for game-over UI.
#[derive(Component)]
struct GameOverUi;

/// The score card itself — the pointer-dismiss target ([`game_over_restart`]
/// hit-tests it): a tap or click must land ON the card, not anywhere on
/// screen, or a routine refocus click (alt-tab back, click the canvas)
/// dismissed the very card the player came back to read.
#[derive(Component)]
struct GameOverCard;

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        // No OnEnter spawn: `rebuild_menu_on_change` builds the missing tree
        // on the first Update frame — one build path, not two (an OnEnter
        // spawn was immediately torn down by the change-tick catch-up
        // rebuild on the same entry).
        app.init_resource::<MenuCursor>()
            .init_resource::<TitleSplash>()
            .add_systems(OnExit(GameState::MainMenu), despawn::<MenuUi>)
            .add_systems(
                Update,
                (
                    // S must not fight T/F/I or the mode-select keys while
                    // the settings screen is open — and taps must not reach
                    // the menu through the settings overlay. The chain makes
                    // same-frame hotkey+tap deterministic and lets the one
                    // rebuild system run after every mutator.
                    cycle_options
                        .run_if(crate::game::settings::settings_closed)
                        .run_if(title_down),
                    menu_select.run_if(crate::game::settings::settings_closed),
                    menu_navigate
                        .run_if(crate::game::settings::settings_closed)
                        .run_if(title_down),
                    // NOT run_if-gated: a skipped system's change ticks
                    // freeze, so a press held through the settings overlay
                    // would fire the frame the screen closed. Running every
                    // frame keeps `Changed<Interaction>` current; the
                    // in-body open check discards overlay-covered presses.
                    menu_tap,
                    // After every reader, so the press that clears the title
                    // card does nothing else on the menu it reveals.
                    dismiss_title,
                    // Gated closed: rebuild-per-edit under the covering
                    // overlay was invisible work, and a skipped system's
                    // frozen ticks make the catch-up fire exactly once on
                    // the close frame — the deferred rebuild for free.
                    rebuild_menu_on_change.run_if(crate::game::settings::settings_closed),
                    // AFTER the rebuild (commands flush between chained
                    // systems), so a freshly built tree's status line is
                    // painted the same frame instead of rendering blank
                    // once — the guarantee the old OnEnter spawn provided.
                    update_controller_status,
                    pulse_press_start,
                )
                    .chain()
                    .in_set(MenuUpdateSet)
                    .run_if(in_state(GameState::MainMenu)),
            )
            .add_systems(OnEnter(GameState::GameOver), spawn_game_over)
            .add_systems(OnExit(GameState::GameOver), despawn::<GameOverUi>)
            .add_systems(
                Update,
                game_over_restart.run_if(in_state(GameState::GameOver)),
            );
    }
}

// ── Main menu ─────────────────────────────────────────────────────────────────

/// Builds the full menu tree. Called by [`rebuild_menu_on_change`] when the
/// tree is missing (menu entry) and whenever a displayed value changes (the
/// old tree is despawned first). With the [`TitleSplash`] up it builds the
/// title card instead.
///
/// The layout is a console sports title screen: the park the menu has
/// picked is live behind it (`field::MenuBackdrop`, with the camera on its
/// lap), and the menu is a side panel over it — the logo in the display
/// face, the three ways to play as large tiles, then a compact GAME SETUP
/// list of option rows (label left, value right), and the device's
/// controls at the foot.
#[allow(clippy::too_many_arguments)]
fn build_menu(
    commands: &mut Commands,
    config: &GameConfig,
    theme: &Theme,
    settings: &Settings,
    cursor: usize,
    device: ActiveDevice,
    splash: bool,
    display: &DisplayFont,
    fit: MenuFit,
) {
    let ui = &theme.ui;
    if splash {
        build_title_card(commands, ui, device, display);
        return;
    }
    // Rows are numbered in spawn order; `focused` marks the cursor's row.
    let mut rows = (0..).map(MenuRow);
    let focused = |row: MenuRow| device != ActiveDevice::Touch && row.0 == cursor;
    // The panel's ink: the theme's card colour, opaque enough to read over
    // a bright day sky.
    let ink = ui.panel_bg.with_alpha(1.0);

    commands
        .spawn((MenuUi, title_root(ui, 0.12)))
        .with_children(|screen| {
            screen
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        // A side panel in landscape; the whole width of a
                        // portrait phone (the UI scale makes that 480 px).
                        width: Val::Percent(100.0),
                        // A phone on its side gets the whole screen: the
                        // ways to play on the left, the setup list in two
                        // columns on the right, every row thumb-sized.
                        max_width: if fit.wide {
                            Val::Percent(100.0)
                        } else {
                            Val::Px(PANEL_WIDTH_PX)
                        },
                        padding: UiRect {
                            left: Val::Px(26.0),
                            right: Val::Px(26.0),
                            top: Val::Px(22.0),
                            bottom: Val::Px(14.0),
                        },
                        flex_direction: if fit.wide {
                            FlexDirection::Row
                        } else {
                            FlexDirection::Column
                        },
                        column_gap: Val::Px(34.0),
                        align_items: AlignItems::Stretch,
                        border: UiRect::right(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(ui.panel_bg.with_alpha(PANEL_ALPHA)),
                    BorderColor::all(ui.accent),
                ))
                .with_children(|panel| {
                    // The panel's two blocks: the logo over the ways to play,
                    // and the setup list over the foot. Stacked in the side
                    // panel, side by side on a wide phone.
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Stretch,
                            flex_shrink: 0.0,
                            width: if fit.wide {
                                Val::Px(PANEL_WIDTH_PX - 52.0)
                            } else {
                                Val::Auto
                            },
                            ..default()
                        })
                        .with_children(|panel| {
                            // ── Logo ──
                            panel.spawn((
                                Text::new("BREAKNECK"),
                                display.at(64.0),
                                TextColor(ui.accent),
                                TextShadow {
                                    offset: Vec2::new(3.0, 4.0),
                                    color: Color::srgba(0.0, 0.0, 0.0, 0.7),
                                },
                                Node {
                                    margin: UiRect::bottom(Val::Px(-12.0)),
                                    ..default()
                                },
                            ));
                            panel
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(10.0),
                                    margin: UiRect::bottom(Val::Px(14.0)),
                                    ..default()
                                })
                                .with_children(|line| {
                                    line.spawn((
                                        Text::new("BASEBALL"),
                                        display.at(30.0),
                                        TextColor(ui.text_primary),
                                    ));
                                    line.spawn((
                                        Node {
                                            flex_grow: 1.0,
                                            height: Val::Px(3.0),
                                            ..default()
                                        },
                                        BackgroundColor(ui.accent),
                                    ));
                                });

                            // ── The ways to play: large tiles ──
                            for (line, subtitle, action) in [
                                (
                                    "1   One Player",
                                    "vs the CPU".to_string(),
                                    MenuAction::Start(GameMode::OnePlayer),
                                ),
                                (
                                    "2   Two Players",
                                    "head to head on one screen".to_string(),
                                    MenuAction::Start(GameMode::TwoPlayers),
                                ),
                                // The season tile carries the stored season's
                                // progress as its subtitle.
                                (
                                    "3   Season",
                                    season_mode::menu_status(settings),
                                    MenuAction::StartSeason,
                                ),
                            ] {
                                let row = rows.next().expect("unbounded row counter");
                                let on = focused(row);
                                // A container, not a bare Text: the tile's padding
                                // and accent edge need a box of their own.
                                panel
                                    .spawn((
                                        Button,
                                        action,
                                        row,
                                        Node {
                                            align_self: AlignSelf::Stretch,
                                            flex_direction: FlexDirection::Column,
                                            justify_content: JustifyContent::Center,
                                            min_height: Val::Px(fit.tile_min_px),
                                            padding: UiRect {
                                                left: Val::Px(14.0),
                                                right: Val::Px(12.0),
                                                top: Val::Px(3.0),
                                                bottom: Val::Px(6.0),
                                            },
                                            margin: UiRect::bottom(Val::Px(5.0)),
                                            border: UiRect::left(Val::Px(5.0)),
                                            border_radius: BorderRadius::all(Val::Px(4.0)),
                                            ..default()
                                        },
                                        BackgroundColor(if on {
                                            ui.accent
                                        } else {
                                            Color::srgba(1.0, 1.0, 1.0, 0.07)
                                        }),
                                        BorderColor::all(if on {
                                            ui.text_primary
                                        } else {
                                            ui.accent.with_alpha(0.55)
                                        }),
                                    ))
                                    .with_children(|tile| {
                                        tile.spawn((
                                            Text::new(row_label(line, on, device)),
                                            display.at(fit.tile_font_px),
                                            TextColor(if on { ink } else { ui.text_primary }),
                                        ));
                                        tile.spawn((
                                            Text::new(subtitle),
                                            TextFont {
                                                font_size: fit.small_font_px,
                                                ..default()
                                            },
                                            TextColor(if on {
                                                ink.with_alpha(0.8)
                                            } else {
                                                ui.text_dim
                                            }),
                                        ));
                                    });
                            }
                        });
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Stretch,
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|panel| {
                            // ── Game setup: compact option rows ──
                            panel.spawn((
                                Text::new("GAME SETUP"),
                                display.at(19.0),
                                TextColor(ui.text_dim),
                                Node {
                                    margin: UiRect {
                                        top: Val::Px(8.0),
                                        bottom: Val::Px(3.0),
                                        ..default()
                                    },
                                    ..default()
                                },
                            ));
                            let options = [
                                (
                                    "F   Field",
                                    config.variant.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Field),
                                ),
                                (
                                    "I   Innings",
                                    config.innings.to_string(),
                                    MenuAction::Cycle(CycleAction::Innings),
                                ),
                                (
                                    "W   Weather",
                                    settings.weather.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Weather),
                                ),
                                (
                                    "N   Time of day",
                                    settings.time_of_day.label().to_string(),
                                    MenuAction::Cycle(CycleAction::TimeOfDay),
                                ),
                                (
                                    "O   Fences",
                                    settings.fences.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Fences),
                                ),
                                (
                                    "T   Theme",
                                    config.theme.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Theme),
                                ),
                                (
                                    "D   CPU difficulty",
                                    settings.difficulty.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Difficulty),
                                ),
                                (
                                    "G   Touch swing",
                                    settings.touch_scheme.label().to_string(),
                                    MenuAction::Cycle(CycleAction::Touch),
                                ),
                                (
                                    "L   Season length",
                                    format!("{} games", settings.season_length),
                                    MenuAction::Cycle(CycleAction::SeasonLength),
                                ),
                                ("S   Settings", "open".to_string(), MenuAction::OpenSettings),
                            ];
                            // The rows' box: one column, or two on a wide phone.
                            panel
                                .spawn(Node {
                                    align_self: AlignSelf::Stretch,
                                    flex_direction: if fit.wide {
                                        FlexDirection::Row
                                    } else {
                                        FlexDirection::Column
                                    },
                                    flex_wrap: if fit.wide {
                                        FlexWrap::Wrap
                                    } else {
                                        FlexWrap::NoWrap
                                    },
                                    justify_content: JustifyContent::SpaceBetween,
                                    ..default()
                                })
                                .with_children(|panel| {
                                    for (label, value, action) in options {
                                        let row = rows.next().expect("unbounded row counter");
                                        let on = focused(row);
                                        // Left/Right step an option, so a focused one shows
                                        // the arrows; Settings only opens.
                                        let arrows = on && matches!(action, MenuAction::Cycle(_));
                                        panel
                                            .spawn((Button, action, row, row_node(on, ui, fit)))
                                            .with_children(|r| {
                                                r.spawn((
                                                    Text::new(row_label(label, on, device)),
                                                    TextFont {
                                                        font_size: fit.option_font_px,
                                                        ..default()
                                                    },
                                                    TextColor(if on {
                                                        ui.text_primary
                                                    } else {
                                                        ui.text_dim
                                                    }),
                                                ));
                                                r.spawn((
                                                    Text::new(""),
                                                    TextFont {
                                                        font_size: fit.option_font_px,
                                                        ..default()
                                                    },
                                                ))
                                                .with_children(|v| {
                                                    let arrow = |s: &str| {
                                                        (
                                                            TextSpan::new(if arrows {
                                                                s
                                                            } else {
                                                                ""
                                                            }),
                                                            TextFont {
                                                                font_size: fit.option_font_px,
                                                                ..default()
                                                            },
                                                            TextColor(ui.text_dim),
                                                        )
                                                    };
                                                    v.spawn(arrow("< "));
                                                    v.spawn((
                                                        TextSpan::new(value),
                                                        TextFont {
                                                            font_size: fit.option_font_px,
                                                            ..default()
                                                        },
                                                        TextColor(ui.accent),
                                                    ));
                                                    v.spawn(arrow(" >"));
                                                });
                                            });
                                    }
                                });

                            // ── Foot: who is connected, and this device's controls ──
                            panel.spawn(Node {
                                flex_grow: 1.0,
                                min_height: Val::Px(8.0),
                                ..default()
                            });
                            panel.spawn((
                                ControllerStatus,
                                Text::new(""),
                                TextFont {
                                    font_size: fit.small_font_px.min(16.0),
                                    ..default()
                                },
                                TextColor(ui.count_ball),
                                Node {
                                    margin: UiRect::bottom(Val::Px(4.0)),
                                    ..default()
                                },
                            ));
                            panel.spawn((
                                Text::new(controls_hint(device)),
                                TextFont {
                                    // Primary ink, not dim: this block is the only
                                    // place the controls are documented before play
                                    // (TODO 75).
                                    font_size: fit.small_font_px.min(16.0),
                                    ..default()
                                },
                                TextColor(ui.text_primary.with_alpha(0.85)),
                                TextLayout::new_with_justify(Justify::Left),
                            ));
                        });
                });

            version_tag(screen, ui);
        });
}

/// The menu panel's widest (UI px): narrow enough to leave most of a
/// landscape screen to the park. A portrait phone is only 480 px wide at
/// its UI scale (`ui::fit_ui_scale`), and the panel takes all of it.
const PANEL_WIDTH_PX: f32 = 480.0;
/// How solid the panel is over the park.
const PANEL_ALPHA: f32 = 0.86;
/// The option rows' type size.
const OPTION_FONT_PX: f32 = 15.0;

/// How big a finger's target should be, in the page's own (CSS) pixels:
/// the 44 pt that phone guidelines ask for.
const THUMB_PX: f32 = 44.0;

/// The sizes the menu is built at. A mouse, keyboard or pad gets the
/// compact authored list. A touchscreen gets rows a thumb can hit: the
/// whole UI is scaled down to fit a phone (`ui::fit_scale`, as low as half
/// size), so the compact rows came out 13 px tall on a phone held sideways
/// and 20 px upright. On touch the rows are sized back up by that scale,
/// as far as the screen has room for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MenuFit {
    /// A phone on its side: the panel takes the whole screen, the setup
    /// list runs in two columns.
    pub wide: bool,
    /// Least height of a setup row (UI px; 0 = as small as its text).
    pub row_min_px: f32,
    pub option_font_px: f32,
    /// Least height of a way-to-play tile.
    pub tile_min_px: f32,
    pub tile_font_px: f32,
    /// Tile subtitles and the foot.
    pub small_font_px: f32,
}

impl Default for MenuFit {
    fn default() -> Self {
        Self {
            wide: false,
            row_min_px: 0.0,
            option_font_px: OPTION_FONT_PX,
            tile_min_px: 0.0,
            tile_font_px: 28.0,
            small_font_px: 13.0,
        }
    }
}

/// The setup list's length, for fitting it to a screen.
const SETUP_ROWS: f32 = 10.0;

/// The menu's sizes for `device` on a window of `window` logical pixels at
/// UI scale `scale`.
pub(crate) fn menu_fit(device: ActiveDevice, window: Vec2, scale: f32) -> MenuFit {
    if device != ActiveDevice::Touch || scale <= 0.0 || window.min_element() <= 0.0 {
        return MenuFit::default();
    }
    // The screen in UI pixels, and a thumb in them.
    let canvas = window / scale;
    let thumb = THUMB_PX / scale;
    // (A tablet on its side is not shrunk: it keeps the side panel and the
    // park beside it.)
    let wide = canvas.x > canvas.y && scale < 0.9;
    // What the rest of the panel needs (logo, tiles, heading, foot), and
    // how many rows stand on top of each other.
    let (reserved, stacked) = if wide {
        (190.0, SETUP_ROWS / 2.0)
    } else {
        (450.0, SETUP_ROWS)
    };
    let row_min_px = ((canvas.y - reserved) / stacked).clamp(OPTION_FONT_PX * 2.0, thumb);
    MenuFit {
        wide,
        row_min_px,
        option_font_px: (15.0 / scale)
            .min(row_min_px * 0.5)
            .clamp(OPTION_FONT_PX, 24.0),
        tile_min_px: if wide {
            ((canvas.y - 170.0) / 3.0 - 5.0).min(thumb * 1.2).max(56.0)
        } else {
            64.0
        },
        tile_font_px: if wide { 34.0 } else { 28.0 },
        small_font_px: (11.0 / scale).clamp(13.0, 20.0),
    }
}

/// The full-screen root both title trees hang from: a light veil over the
/// park, so the panel and logo read on any sky.
fn title_root(ui: &crate::game::theme::UiTheme, veil: f32) -> impl Bundle {
    let (tier, mut node, _) = overlay_root(z::MENU, OverlayPaint::Opaque, ui);
    node.align_items = AlignItems::Stretch;
    node.justify_content = JustifyContent::FlexStart;
    (
        tier,
        node,
        // Not the overlay scrim: the park behind is the point. A real
        // (non-zero) alpha, and kept extracting on wasm, where a
        // near-transparent root that nothing repaints stops rendering its
        // subtree (`ui::KeepAliveUi`).
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, veil)),
        KeepAliveUi,
    )
}

/// The build identifier in the corner, so bug reports can name a version.
/// Top right: the foot of a portrait phone's full-width panel is the
/// controls hint, and the logo leaves the top-right corner free.
fn version_tag(screen: &mut ChildSpawnerCommands, ui: &crate::game::theme::UiTheme) {
    screen.spawn((
        Text::new(concat!("v", env!("CARGO_PKG_VERSION"))),
        TextFont {
            font_size: 12.0,
            ..default()
        },
        TextColor(ui.text_dim),
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(10.0),
            top: Val::Px(8.0),
            ..default()
        },
    ));
}

/// The title card the game boots to (when the app shows one — see
/// [`TitleSplash`]): the logo large over the park and a pulsing prompt for
/// this device. Any press moves on to the menu ([`dismiss_title`]).
fn build_title_card(
    commands: &mut Commands,
    ui: &crate::game::theme::UiTheme,
    device: ActiveDevice,
    display: &DisplayFont,
) {
    let shadow = TextShadow {
        offset: Vec2::new(4.0, 6.0),
        color: Color::srgba(0.0, 0.0, 0.0, SHADOW_ALPHA),
    };
    commands
        .spawn((MenuUi, title_root(ui, 0.22)))
        .with_children(|screen| {
            screen
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                })
                .with_children(|col| {
                    col.spawn((
                        Text::new("BREAKNECK"),
                        display.at(118.0),
                        TextColor(ui.accent),
                        shadow,
                        Node {
                            margin: UiRect::bottom(Val::Px(-22.0)),
                            ..default()
                        },
                    ));
                    col.spawn((
                        Text::new("BASEBALL"),
                        display.at(50.0),
                        TextColor(ui.text_primary),
                        shadow,
                    ));
                    col.spawn((
                        Node {
                            width: Val::Px(220.0),
                            height: Val::Px(3.0),
                            margin: UiRect::vertical(Val::Px(14.0)),
                            ..default()
                        },
                        BackgroundColor(ui.accent),
                    ));
                    col.spawn((
                        PressStartPrompt,
                        Text::new(press_start_label(device)),
                        display.at(30.0),
                        TextColor(ui.text_primary),
                        shadow,
                        Node {
                            margin: UiRect::top(Val::Px(70.0)),
                            ..default()
                        },
                    ));
                });
            version_tag(screen, ui);
        });
}

/// The title card's prompt for the device in hand.
fn press_start_label(device: ActiveDevice) -> &'static str {
    match device {
        ActiveDevice::Gamepad => "PRESS START",
        ActiveDevice::Keyboard => "PRESS ENTER",
        ActiveDevice::Touch => "TAP TO START",
    }
}

/// A GAME SETUP row's layout: the panel's full width, label left and value
/// right, with the line spacing as padding so a tap anywhere on the list
/// lands on the nearest row instead of a dead gap — on a phone the rows
/// are only a few millimetres tall. The focused row is lit with an accent
/// edge.
fn row_node(focused: bool, ui: &crate::game::theme::UiTheme, fit: MenuFit) -> impl Bundle {
    (
        Node {
            align_self: AlignSelf::Stretch,
            // Two columns on a wide phone (the gap between them is the
            // space the pair leaves).
            width: if fit.wide {
                Val::Percent(49.0)
            } else {
                Val::Auto
            },
            min_height: Val::Px(fit.row_min_px),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect {
                left: Val::Px(10.0),
                right: Val::Px(10.0),
                top: Val::Px(ROW_GAP_PX / 2.0),
                bottom: Val::Px(ROW_GAP_PX / 2.0),
            },
            border: UiRect::left(Val::Px(3.0)),
            ..default()
        },
        BackgroundColor(if focused {
            Color::srgba(1.0, 1.0, 1.0, 0.12)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.02)
        }),
        BorderColor::all(if focused {
            ui.accent
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.0)
        }),
    )
}

/// The spacing between GAME SETUP rows, carried as their padding.
const ROW_GAP_PX: f32 = 6.0;

/// A row's label for the active device: the leading hotkey column ("F   ")
/// is a keyboard instruction, so other devices drop it; a cursor marker
/// pads every row when a cursor is shown (the default font is monospace,
/// so the marker never shifts the column).
fn row_label(label: &str, focused: bool, device: ActiveDevice) -> String {
    let text = match device {
        ActiveDevice::Keyboard => label,
        _ => label.split_once("   ").map_or(label, |(_, rest)| rest),
    };
    match (device, focused) {
        (ActiveDevice::Touch, _) => text.to_string(),
        (_, true) => format!("> {text}"),
        (_, false) => format!("  {text}"),
    }
}

/// The control summary for the active device only — this block is the one
/// place the controls are documented before play (TODO 75).
fn controls_hint(device: ActiveDevice) -> String {
    const RUNNER: &str = "Esc pauses and lists every control";
    match device {
        ActiveDevice::Gamepad => "D-pad / stick: move   A: choose   Left/Right: change\nStart: play   Select: settings   B: back\nIn play: stick aims, A pitches or swings\nB: steal / pick off   Y: bunt / walk\nStart pauses and lists every control"
            .to_string(),
        ActiveDevice::Keyboard => format!(
            "1 2 3: play  F I T D W N O G L: options  S: settings\nArrows + Enter also move and choose\nP1: WASD + Space   P2: Arrows + Right-Ctrl\nE / R-Shift: steal, pick off   Q / Slash: bunt, walk\n{RUNNER}{}",
            creator_hint()
        ),
        ActiveDevice::Touch => {
            "Tap a line to choose it or change its value\nTouch swing picks how you swing on screen"
                .to_string()
        }
    }
}

/// Dev-only hint line for the Creator stage (`--features debug`), appended to
/// the menu's control summary.
#[cfg(feature = "debug")]
fn creator_hint() -> &'static str {
    "\nC — player creator (dev)"
}

#[cfg(not(feature = "debug"))]
fn creator_hint() -> &'static str {
    ""
}

fn update_controller_status(
    pads: Query<(), With<Gamepad>>,
    device: Res<ActiveDevice>,
    mut query: Query<&mut Text, With<ControllerStatus>>,
) {
    // The two common counts are static strings, so menu frames stay
    // allocation-free and `set_text_if_neq` guards the write (glyph
    // re-shaping is the expensive part); only n >= 2 formats. Derived per
    // frame, no caches: a `Local` count silently survived menu rebuilds,
    // and its `Added`-repair query shipped a B0001 on first authoring —
    // the derived form has nothing to invalidate.
    let msg: std::borrow::Cow<'static, str> = match pads.iter().count() {
        // A phone has no keyboard to fall back to.
        0 if *device == ActiveDevice::Touch => "Touch controls active".into(),
        0 => "No controllers detected - keyboard fallback active".into(),
        1 => "1 controller connected".into(),
        n => format!("{n} controllers connected").into(),
    };
    for mut text in &mut query {
        crate::game::ui::set_text_if_neq(&mut text, &msg);
    }
}

/// Applies one option cycle. Shared by the hotkey, cursor and tap systems
/// so the input paths can never drift apart.
fn apply_cycle(
    action: CycleAction,
    config: &mut ResMut<GameConfig>,
    theme: &mut ResMut<Theme>,
    settings: &mut ResMut<Settings>,
) {
    // Taking the `ResMut`s (not `&mut T`) keeps change detection honest:
    // only the resource the matched arm actually dereferences is marked
    // changed — a Field press must not persist the settings store or retint
    // the theme's materials.
    match action {
        CycleAction::Field => {
            config.variant = config.variant.next();
            // A new park brings its own regulation length; I re-cycles from there.
            config.innings = config.variant.rules().counts.innings;
        }
        CycleAction::Innings => config.innings = variant::next_innings(config.innings),
        CycleAction::Theme => {
            config.theme = config.theme.next();
            **theme = config.theme.build();
        }
        CycleAction::Touch => settings.touch_scheme = settings.touch_scheme.next(),
        CycleAction::Difficulty => settings.difficulty = settings.difficulty.next(),
        CycleAction::Weather => settings.weather = settings.weather.next(),
        CycleAction::Fences => settings.fences = settings.fences.next(),
        CycleAction::TimeOfDay => settings.time_of_day = settings.time_of_day.next(),
        CycleAction::SeasonLength => {
            settings.season_length =
                crate::game::season::next_season_length(settings.season_length);
        }
    }
}

/// The one build/rebuild path: builds the tree when it's missing (menu
/// entry — there is no OnEnter spawn), and tears it down and rebuilds it
/// whenever anything the menu displays changed — straight off the displayed
/// resources' own change ticks, so a new mutator (a settings-screen row, a
/// future hotkey) can never forget to flag a hand-rolled dirty bit. The
/// missing-tree trigger, not tick catch-up, is what makes re-entry correct:
/// this system's ticks advance every frame it runs, so an untouched game
/// leaves nothing "changed" by the next menu. Chained last (see the
/// plugin), so a hotkey and a tap landing on the same frame still trigger
/// exactly one rebuild. Settings edits made while the overlay covers the
/// menu rebuild as they happen — invisible, and the user-action cost class
/// the menu already accepts per press.
#[allow(clippy::too_many_arguments)]
fn rebuild_menu_on_change(
    menu_q: Query<Entity, With<MenuUi>>,
    next_state: Res<NextState<GameState>>,
    config: Res<GameConfig>,
    theme: Res<Theme>,
    settings: Res<Settings>,
    cursor: Res<MenuCursor>,
    device: Res<ActiveDevice>,
    splash: Res<TitleSplash>,
    display: Res<DisplayFont>,
    (ui_scale, windows): (
        Res<UiScale>,
        Query<&Window, With<bevy::window::PrimaryWindow>>,
    ),
    mut built_fit: Local<Option<MenuFit>>,
    mut commands: Commands,
) {
    // The sizes for this screen: a turned phone or a resized window is a
    // rebuild like any displayed value.
    let fit = windows.single().map_or_else(
        |_| MenuFit::default(),
        |w| menu_fit(*device, w.size(), ui_scale.0),
    );
    // The missing-tree build is unconditional — even a pending transition
    // must not suppress it (a bailed/re-decided launch would otherwise
    // leave a blank screen with ticks already advanced past the changes,
    // so nothing would ever rebuild). The pending bail only skips the
    // pointless *re*build on a launch frame (`StartGame::start` writes
    // `config.mode`, which reads as a display change while the whole tree
    // is about to be torn down by OnExit).
    let missing = menu_q.is_empty();
    if !missing
        && (crate::game::transition_pending(&next_state)
            || !(config.is_changed()
                || theme.is_changed()
                || settings.is_changed()
                || cursor.is_changed()
                || device.is_changed()
                || splash.is_changed()
                || display.is_changed()
                || *built_fit != Some(fit)))
    {
        return;
    }
    *built_fit = Some(fit);
    crate::game::despawn_all(&mut commands, &menu_q);
    build_menu(
        &mut commands,
        &config,
        &theme,
        &settings,
        cursor.0,
        *device,
        splash.up,
        &display,
        fit,
    );
}

/// Everything launching a game mutates, bundled so `menu_select` and
/// `menu_tap` share one signature and a new launch dependency touches one
/// struct instead of five loose parameters at three sites.
#[derive(bevy::ecs::system::SystemParam)]
struct StartGame<'w, 's> {
    config: ResMut<'w, GameConfig>,
    controllers: ResMut<'w, Controllers>,
    rules: ResMut<'w, Ruleset>,
    field: ResMut<'w, FieldSpec>,
    settings: ResMut<'w, Settings>,
    season_game: ResMut<'w, SeasonGame>,
    next_state: ResMut<'w, NextState<GameState>>,
    pads: Query<'w, 's, Entity, With<Gamepad>>,
}

impl StartGame<'_, '_> {
    /// Locks in a mode and launches the game. Shared by key/pad select and
    /// taps — including how pads are enumerated, so the two start paths can
    /// never assign controllers differently.
    fn start(&mut self, mode: GameMode) {
        self.launch(mode, false);
    }

    /// Starts the stored season's next game (a new season when none is
    /// running) — a one-player game the season records when it ends.
    fn start_season(&mut self) {
        self.launch(GameMode::OnePlayer, true);
    }

    fn launch(&mut self, mode: GameMode, season: bool) {
        // Two launchers share this seam (keys and taps run in one chain): a
        // second same-frame call must not override the mode the first
        // chose, reassigning controllers to a game nobody selected.
        if crate::game::transition_pending(&self.next_state) {
            return;
        }
        if season {
            season_mode::begin_season(&mut self.settings);
        }
        // Written on every launch, so an exhibition after a season game
        // never inherits the flag.
        self.season_game.0 = season;
        let pad_entities: Vec<Entity> = self.pads.iter().collect();
        self.config.mode = mode;
        *self.controllers = assign_controllers(mode, &pad_entities);
        // Materialize the chosen variant so every gameplay system reads this
        // game's rules and park; the menu's game-length choice overrides the
        // variant's default.
        *self.rules = self.config.variant.rules();
        self.rules.counts.innings = self.config.innings;
        // The fences the menu picked move the park's wall.
        *self.field = self.settings.fences.apply(self.config.variant.field());
        (*self.next_state).set_if_neq(GameState::Playing);
    }
}

/// Cycles the field (**F**), innings (**I**), theme (**T**), CPU
/// difficulty (**D**), touch swing scheme (**G**), season length (**L**),
/// weather (**W**), fences (**O**) and time of day (**N**);
/// the rebuild system picks the edit up off the
/// resource's change tick. Keyboard only: a pad changes options through the
/// cursor ([`menu_navigate`]), so its face buttons keep their conventional
/// roles instead of each owning an option.
fn cycle_options(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut config: ResMut<GameConfig>,
    mut theme: ResMut<Theme>,
    mut settings: ResMut<Settings>,
) {
    // One row per hotkey: keyboard key, the cycle.
    const HOTKEYS: [(KeyCode, CycleAction); 9] = [
        (KeyCode::KeyF, CycleAction::Field),
        (KeyCode::KeyI, CycleAction::Innings),
        (KeyCode::KeyT, CycleAction::Theme),
        (KeyCode::KeyD, CycleAction::Difficulty),
        (KeyCode::KeyG, CycleAction::Touch),
        (KeyCode::KeyL, CycleAction::SeasonLength),
        (KeyCode::KeyW, CycleAction::Weather),
        (KeyCode::KeyO, CycleAction::Fences),
        (KeyCode::KeyN, CycleAction::TimeOfDay),
    ];
    for (key, action) in HOTKEYS {
        if keyboard.just_pressed(key) {
            apply_cycle(action, &mut config, &mut theme, &mut settings);
        }
    }
}

/// The keyboard's direct launch keys (**1** / **2**, **3** for the season).
/// Pads launch through the cursor ([`menu_navigate`]).
fn menu_select(keyboard: Res<ButtonInput<KeyCode>>, mut launch: StartGame) {
    if keyboard.just_pressed(KeyCode::Digit3) || keyboard.just_pressed(KeyCode::Numpad3) {
        launch.start_season();
        return;
    }
    let want_one =
        keyboard.just_pressed(KeyCode::Digit1) || keyboard.just_pressed(KeyCode::Numpad1);
    let want_two =
        keyboard.just_pressed(KeyCode::Digit2) || keyboard.just_pressed(KeyCode::Numpad2);

    let mode = if want_two {
        GameMode::TwoPlayers
    } else if want_one {
        GameMode::OnePlayer
    } else {
        return;
    };

    launch.start(mode);
}

/// The cursor path (gamepad, plus keyboard arrows/Enter): Up/Down move the
/// focus over the [`MenuRow`]s, wrapping; **A** / Enter performs the
/// focused row's [`MenuAction`]; Left/Right step a focused option (every
/// option only cycles forward, so both directions step it); **Start** plays
/// — the focused mode, or One Player from an option row. **B** has nothing
/// to back out of here; it closes the settings screen (`toggle_settings`).
#[allow(clippy::too_many_arguments)]
fn menu_navigate(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<(Entity, &Gamepad)>,
    rows: Query<(&MenuRow, &MenuAction)>,
    mut latch: Local<StickLatch>,
    mut cursor: ResMut<MenuCursor>,
    mut theme: ResMut<Theme>,
    mut open: ResMut<SettingsOpen>,
    mut settings_cursor: ResMut<crate::game::settings::SettingsCursorRow>,
    mut launch: StartGame,
) {
    // Read every frame (before any early-out) so the stick latch tracks.
    let nav = menu_nav(&keyboard, &pads, &mut latch);
    let start = pads
        .iter()
        .any(|(_, p)| p.just_pressed(GamepadButton::Start));
    // A launch already decided this frame (`menu_select`, earlier in the
    // chain) must not be followed by an option edit — see `menu_tap`.
    if !(nav.any() || start) || crate::game::transition_pending(&launch.next_state) {
        return;
    }
    let count = rows.iter().count();
    if count == 0 {
        return;
    }
    let mut row = cursor.0.min(count - 1);
    if nav.up {
        row = row.checked_sub(1).unwrap_or(count - 1);
    }
    if nav.down {
        row = (row + 1) % count;
    }
    // Guarded: the cursor's change tick triggers a menu rebuild.
    if cursor.0 != row {
        cursor.0 = row;
    }
    let Some(action) = rows.iter().find_map(|(r, a)| (r.0 == row).then_some(*a)) else {
        return;
    };
    if start {
        match action {
            MenuAction::Start(mode) => launch.start(mode),
            MenuAction::StartSeason => launch.start_season(),
            _ => launch.start(GameMode::OnePlayer),
        }
        return;
    }
    match action {
        MenuAction::Start(mode) if nav.confirm => launch.start(mode),
        MenuAction::StartSeason if nav.confirm => launch.start_season(),
        MenuAction::OpenSettings if nav.confirm => {
            crate::game::settings::open_settings(&mut open, &mut settings_cursor);
        }
        MenuAction::Cycle(cycle) if nav.confirm || nav.left || nav.right => {
            apply_cycle(cycle, &mut launch.config, &mut theme, &mut launch.settings);
        }
        _ => {}
    }
}

/// The touch/mouse path: a pressed menu line performs its [`MenuAction`].
/// Suppressed while the settings screen is open (see the plugin) so taps
/// can't reach the menu through the overlay.
#[allow(clippy::too_many_arguments)]
fn menu_tap(
    buttons: Query<(Entity, &MenuAction, &ComputedNode, &UiGlobalTransform), With<Button>>,
    interactions: Query<&Interaction, (Changed<Interaction>, With<Button>)>,
    touches: Res<Touches>,
    ui_scale: Res<UiScale>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut theme: ResMut<Theme>,
    mut open: ResMut<SettingsOpen>,
    mut cursor: ResMut<crate::game::settings::SettingsCursorRow>,
    splash: Res<TitleSplash>,
    mut launch: StartGame,
) {
    if open.0 || splash.up {
        // The settings overlay (or the title card) is up: observe (and thereby consume) this
        // frame's interaction changes, but act on none of them.
        return;
    }
    // A launch already decided this frame (`menu_select` runs earlier in
    // the chain): a same-frame option tap must not mutate `GameConfig`
    // AFTER `StartGame::start` materialized the Ruleset/FieldSpec from it —
    // the game would play settings the menu no longer displays.
    if crate::game::transition_pending(&launch.next_state) {
        return;
    }
    // O(1) early-out on the no-input frame (in-body, so `Changed` ticks
    // stay fresh): the per-button lookups and rect math below can only act
    // when an edge or a pointer press exists.
    if interactions.is_empty() && !crate::game::input::pointer_pressed(&touches, &mouse) {
        return;
    }
    for (entity, action, node, transform) in &buttons {
        if !crate::game::input::button_pressed(
            &interactions,
            entity,
            &touches,
            &mouse,
            crate::game::input::node_screen_rect(node, transform, &ui_scale),
        ) {
            continue;
        }
        match *action {
            MenuAction::Start(mode) => {
                launch.start(mode);
                return;
            }
            MenuAction::StartSeason => {
                launch.start_season();
                return;
            }
            MenuAction::OpenSettings => {
                // The one open transition (parks, then opens) — this path
                // runs BEFORE the settings chain, so `toggle_settings`'
                // while-closed park never sees a tap-open frame.
                crate::game::settings::open_settings(&mut open, &mut cursor);
                // Stop — a second same-frame press (two fingers) must not
                // cycle an option or start a game under the overlay that
                // just opened (`tap_settings_row` stops on close the same
                // way).
                return;
            }
            MenuAction::Cycle(cycle) => {
                apply_cycle(cycle, &mut launch.config, &mut theme, &mut launch.settings);
                // Stop like the arms above: ONE activation per frame is
                // this system's rule (`Start` and `OpenSettings` already
                // said so), and falling through made a multi-touch frame
                // apply several actions in query — i.e. spawn — order.
                // Cycling Field also rewrites innings from the new park,
                // so a stray second hit changed a value nobody chose.
                return;
            }
        }
    }
}

/// Any press — a key, a pad button, a tap or click — clears the title card
/// and brings the menu in. Chained after every menu reader, which skip (or
/// discard) input while the card is up, so the clearing press acts on
/// nothing underneath.
fn dismiss_title(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    touches: Res<Touches>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut splash: ResMut<TitleSplash>,
) {
    if !splash.up {
        return;
    }
    let pressed = keyboard.get_just_pressed().next().is_some()
        || pads.iter().any(|p| p.get_just_pressed().next().is_some())
        || crate::game::input::pointer_pressed(&touches, &mouse);
    if pressed {
        splash.up = false;
    }
}

/// Breathes the title card's prompt in and out (real time, so it pulses
/// at the same pace whatever the game clock does). Derived from the clock
/// each frame — no timer resource ticking beside the rendered text, which
/// stalls its extraction on WebGL2 (wasm-ui-and-present skill).
fn pulse_press_start(
    time: Res<Time<Real>>,
    theme: Res<Theme>,
    mut prompts: Query<(&mut TextColor, &mut TextShadow), With<PressStartPrompt>>,
) {
    let wave = 0.5 + 0.5 * (time.elapsed_secs() * PULSE_RATE).sin();
    let alpha = 0.35 + 0.65 * wave;
    for (mut color, mut shadow) in &mut prompts {
        crate::game::ui::set_color_if_neq(&mut color, theme.ui.text_primary.with_alpha(alpha));
        // The shadow fades with the face, or it stands alone as a ghost.
        let faded = shadow.color.with_alpha(SHADOW_ALPHA * alpha * alpha);
        if shadow.color != faded {
            shadow.color = faded;
        }
    }
}

/// The title card's drop-shadow strength.
const SHADOW_ALPHA: f32 = 0.7;

/// The prompt's pulse (radians per second): about one breath a second.
const PULSE_RATE: f32 = 5.0;

// ── Game over ─────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn spawn_game_over(
    mut commands: Commands,
    time: Res<Time<Real>>,
    score: Res<ScoreBoard>,
    theme: Res<Theme>,
    device: Res<ActiveDevice>,
    season_game: Res<SeasonGame>,
    settings: Res<Settings>,
    best: Option<Res<crate::game::highlight::BestPlay>>,
) {
    // A season game's card also carries the league table (already updated —
    // `season_mode` records on the Playing → GameOver transition).
    let season = settings.season.as_ref().filter(|_| season_game.0);
    // Armed alongside the card it guards, so the two can't drift apart.
    commands.insert_resource(GameOverGrace(time.elapsed_secs()));
    let ui = &theme.ui;
    let (winner, color) = if score.home_runs > score.away_runs {
        ("HOME WINS", theme.home.jersey)
    } else if score.away_runs > score.home_runs {
        ("AWAY WINS", theme.away.jersey)
    } else {
        ("TIE GAME", ui.text_primary)
    };

    commands
        .spawn((
            GameOverUi,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(ui.panel_bg.with_alpha(0.92)),
        ))
        .with_children(|screen| {
            screen
                .spawn((
                    GameOverCard,
                    Node {
                        padding: UiRect::axes(Val::Px(50.0), Val::Px(34.0)),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(14.0),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(16.0)),
                        ..default()
                    },
                    BackgroundColor(ui.panel_bg),
                    BorderColor::all(ui.panel_border),
                ))
                .with_children(|card| {
                    card.spawn((
                        Text::new(winner),
                        TextFont {
                            font_size: 52.0,
                            ..default()
                        },
                        TextColor(color),
                    ));
                    card.spawn((
                        Text::new(format!(
                            "Final   AWAY {}  -  HOME {}",
                            score.away_runs, score.home_runs
                        )),
                        TextFont {
                            font_size: 28.0,
                            ..default()
                        },
                        TextColor(ui.text_primary),
                    ));
                    // The play of the game: the one moment worth naming.
                    if let Some(line) = best.as_ref().and_then(|b| b.line()) {
                        card.spawn((
                            Text::new("PLAY OF THE GAME"),
                            TextFont {
                                font_size: 15.0,
                                ..default()
                            },
                            TextColor(ui.text_dim),
                        ));
                        card.spawn((
                            Text::new(line),
                            TextFont {
                                font_size: 22.0,
                                ..default()
                            },
                            TextColor(ui.accent),
                        ));
                    }
                    if let Some(season) = season {
                        card.spawn((
                            Text::new(season.next_line()),
                            TextFont {
                                font_size: 22.0,
                                ..default()
                            },
                            TextColor(ui.accent),
                        ));
                        card.spawn((
                            Text::new(season.standings_rows().join("\n")),
                            TextFont {
                                font_size: 17.0,
                                ..default()
                            },
                            TextColor(ui.text_primary),
                            TextLayout::new_with_justify(Justify::Left),
                        ));
                    }
                    card.spawn((
                        Text::new(match *device {
                            ActiveDevice::Keyboard => "Enter  -  back to the menu",
                            ActiveDevice::Gamepad => "A  -  back to the menu",
                            ActiveDevice::Touch => "Tap the card  -  back to the menu",
                        }),
                        TextFont {
                            font_size: 17.0,
                            ..default()
                        },
                        TextColor(ui.text_dim),
                    ));
                });
        });
}

/// Guards the final score card against being dismissed by the tail of an
/// input mash: the swing button (Space, pad A, and every tap under the Tap
/// scheme) is also a restart key, so the last pitch's inputs would otherwise
/// skip the card before it could be read. A timestamp (game-over instant),
/// not a timer: nothing to tick, so nothing to dirty. Stamped and compared
/// on the REAL clock, so no juice writer that leaks `relative_speed` past
/// `OnExit(Playing)` can ever stretch the lockout.
#[derive(Resource)]
struct GameOverGrace(f32);

/// How long the card ignores the input tail, in seconds.
const GAME_OVER_GRACE_SECS: f32 = 1.0;

#[allow(clippy::too_many_arguments)]
fn game_over_restart(
    time: Res<Time<Real>>,
    grace: Res<GameOverGrace>,
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    touches: Res<Touches>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    card: Query<(&ComputedNode, &UiGlobalTransform), With<GameOverCard>>,
    ui_scale: Res<UiScale>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if time.elapsed_secs() - grace.0 < GAME_OVER_GRACE_SECS {
        return;
    }
    // Pointer dismissal must land ON the card (see [`GameOverCard`]).
    // Lazy (a closure, short-circuited by the keyboard/pad arms), and
    // `pointer_on_rect` alone: it already requires a just-pressed touch or
    // click, so a separate `pointer_pressed` pre-check would be a second
    // spelling of the same press condition — two encodings that can drift.
    let pointer_on_card = || {
        card.single().is_ok_and(|(node, transform)| {
            crate::game::input::pointer_on_rect(
                &touches,
                &mouse,
                windows.single().ok(),
                crate::game::input::node_screen_rect(node, transform, &ui_scale),
            )
        })
    };
    let confirm = keyboard.just_pressed(KeyCode::Enter)
        || keyboard.just_pressed(KeyCode::Space)
        || pads.iter().any(|p| p.just_pressed(GamepadButton::South))
        || pointer_on_card();
    if confirm {
        (*next_state).set_if_neq(GameState::MainMenu);
    }
}

// ── Shared ────────────────────────────────────────────────────────────────────

/// Generic despawn-by-marker used on state exit.
fn despawn<T: Component>(mut commands: Commands, query: Query<Entity, With<T>>) {
    crate::game::despawn_all(&mut commands, &query);
}

#[cfg(test)]
#[path = "menu.test.rs"]
mod tests;
