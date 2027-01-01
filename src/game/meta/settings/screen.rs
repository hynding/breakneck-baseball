//! The settings screen: spawn/paint of its UI and the input systems that
//! drive it (opened with **S** on the main menu; see `super`'s
//! [`super::SettingsPlugin`]).

use bevy::prelude::*;

use bevy::color::Alpha;

#[cfg(test)]
use super::BattingStyle;
use super::{Settings, SettingsOpen};
use crate::game::input::{ActiveDevice, Controllers, StickLatch, menu_nav};
use crate::game::quality::{ActiveQuality, ForcedTier};
use crate::game::theme::Theme;
use crate::game::ui::{
    KeepAliveUi, OverlayPaint, hidden_tint, overlay_card, overlay_root, set_color_if_neq,
    set_text_if_neq, z,
};
use crate::game::{GameState, Team, batting};

// ── Settings screen ──────────────────────────────────────────────────────────

/// Root of the settings screen (full-screen centered column overlay).
#[derive(Component)]
pub(super) struct SettingsUi;

/// The screen's inner card — the opaque panel that occludes the menu behind
/// it while open (mirrors `subs.rs`'s `SubsUi`/`SubsCard` split: the menu
/// isn't a 3D backdrop like gameplay, so the overlay needs its own solid
/// panel rather than relying on world geometry to read as "in front").
#[derive(Component)]
pub(super) struct SettingsCard;

/// The screen's title line ("SETTINGS" while open).
#[derive(Component)]
pub(super) struct SettingsTitle;

/// Label text for each row — tinted to show the cursor row.
#[derive(Component)]
pub(super) struct SettingsRowLabel;

/// Value text for each row (styles, trail, colour, volume).
#[derive(Component)]
pub(super) struct SettingsRowText;

/// The row an element belongs to — the one index per entity, shared by the
/// label and value markers so paint and tap can never disagree about which
/// row an entity is.
#[derive(Component)]
pub(super) struct SettingsRowIndex(usize);

/// The vertical spacing between settings lines, carried as each line's
/// padding rather than a card row gap so no gap is dead to a tap.
const ROW_PAD_PX: f32 = 8.0;

/// A settings row's width (UI px): fits a portrait phone's 480 px design
/// width with the card's padding.
const ROW_WIDTH_PX: f32 = 420.0;

/// The widest a row's value runs before it wraps (UI px).
const VALUE_MAX_PX: f32 = 250.0;

/// Which row the cursor is on (0..ROW_LABELS.len()).
#[derive(Resource, Default)]
pub struct SettingsCursorRow(usize);

impl SettingsCursorRow {
    /// Rests the cursor on the top row — the ONE parking encoding. Takes
    /// the `ResMut` (the `set_text_if_neq` pattern) so the guard's read
    /// never dirties the change tick the settings paint gates on:
    /// `toggle_settings` parks every frame the screen is closed, and an
    /// unconditional `&mut` there would repaint the (closed) screen per
    /// frame. Callers: `toggle_settings` (every close), `menu_tap`'s
    /// tap-open (the one open path the while-closed park never sees), and
    /// `close_settings_on_exit` (state-exit safety net).
    pub fn park(this: &mut ResMut<Self>) {
        if this.0 != 0 {
            this.0 = 0;
        }
    }
}

/// The ONE settings-open transition (the `press_quit` pattern): parks the
/// cursor, then opens — so a reopen can never start on CLOSE, whatever
/// path opened the screen. `toggle_settings`' while-closed park still
/// covers closes; this covers opens, including any path (like the menu's
/// "S Settings" tap, which runs before the settings chain) the while-closed
/// park never sees.
pub fn open_settings(open: &mut SettingsOpen, cursor: &mut ResMut<SettingsCursorRow>) {
    SettingsCursorRow::park(cursor);
    open.0 = true;
}

// Row indices, named once and used by both `paint_settings_screen` and
// `cycle_row` — inserting a row means touching these consts, not hunting
// magic numbers through two match statements (this file already paid that
// renumbering tax once).
const ROW_P1_STYLE: usize = 0;
const ROW_P2_STYLE: usize = 1;
const ROW_TOUCH: usize = 2;
const ROW_FIELDING: usize = 3;
const ROW_RUNNING: usize = 4;
const ROW_TRAIL: usize = 5;
const ROW_TRAIL_COLOR: usize = 6;
const ROW_REDUCE_MOTION: usize = 7;
const ROW_CAMERA_STYLE: usize = 8;
const ROW_SHAKE: usize = 9;
const ROW_DUEL_FOV: usize = 10;
const ROW_REPLAYS: usize = 11;
const ROW_STRIKE_ZONE: usize = 12;
const ROW_GRAPHICS: usize = 13;
const ROW_VOLUME: usize = 14;
/// The CLOSE pseudo-row (tap / Left / Right closes the screen — the touch
/// equivalent of Esc). Keep it last; keep the array below in index order.
const ROW_CLOSE: usize = 15;

const ROW_LABELS: [&str; ROW_CLOSE + 1] = [
    "P1 BATTING STYLE",
    "P2 BATTING STYLE",
    "P1 TOUCH SWING",
    "FIELDING",
    "BASE RUNNING",
    "PITCH TRAIL",
    "TRAIL COLOR",
    "REDUCE MOTION",
    "CAMERA STYLE",
    "CAMERA SHAKE",
    "DUEL VIEW FOV",
    "REPLAYS",
    "STRIKE ZONE",
    "GRAPHICS",
    "VOLUME",
    "CLOSE",
];

/// Two-state row value text.
fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

/// Builds the settings screen once at startup, painted behind
/// [`hidden_tint`] per the wasm UI rule (see `subs.rs`): spawned once, shown
/// and hidden only by mutating the children of this root — never despawned
/// or respawned mid-session.
pub(super) fn spawn_settings_screen(mut commands: Commands, theme: Res<Theme>) {
    let ui = &theme.ui;
    commands
        .spawn((
            SettingsUi,
            KeepAliveUi,
            // Hidden by `Visibility` on top of the tint (TODO 97): the
            // tinted card ghosted wherever it overlapped a black sky.
            Visibility::Hidden,
            overlay_root(z::SETTINGS, OverlayPaint::Hidden, ui),
        ))
        .with_children(|root| {
            root.spawn((
                SettingsCard,
                KeepAliveUi,
                // No row gap: the rows' own padding spaces them, so the
                // whole card height is tappable (see `row_part`).
                overlay_card(OverlayPaint::Hidden, Vec2::new(24.0, 20.0), 0.0, ui),
            ))
            .with_children(|card| {
                card.spawn((
                    SettingsTitle,
                    Text::new(""),
                    TextFont {
                        font_size: 28.0,
                        ..default()
                    },
                    TextColor(ui.accent),
                    Node {
                        margin: UiRect::bottom(Val::Px(ROW_PAD_PX)),
                        ..default()
                    },
                ));
                // The ONE row-part bundle: label and value are two entities
                // making up one tappable row, so both carry `Button` and
                // the row index (a touch anywhere on the row selects and
                // cycles it). One body, so a component every part needs
                // can't reach one and miss the other — leaving a row half
                // that renders but never taps. The label grows to fill the
                // row and both parts split the row gap as padding, so a
                // finger that lands between the words, or between two
                // lines, still hits a row.
                let row_part = |i: usize, font_size: f32, color: Color, node: Node, justify| {
                    (
                        Button,
                        SettingsRowIndex(i),
                        Text::new(""),
                        TextFont {
                            font_size,
                            ..default()
                        },
                        TextColor(color),
                        TextLayout::new_with_justify(justify),
                        Node {
                            padding: UiRect::vertical(Val::Px(ROW_PAD_PX / 2.0)),
                            ..node
                        },
                    )
                };
                // Label and value share one line (13 rows stacked two lines
                // each ran off a phone in both orientations); a long value
                // wraps inside its cap instead of widening the card.
                for i in 0..ROW_LABELS.len() {
                    card.spawn(Node {
                        width: Val::Px(ROW_WIDTH_PX),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Stretch,
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn((
                            SettingsRowLabel,
                            row_part(
                                i,
                                18.0,
                                ui.text_primary,
                                Node {
                                    flex_grow: 1.0,
                                    ..default()
                                },
                                Justify::Left,
                            ),
                        ));
                        row.spawn((
                            SettingsRowText,
                            row_part(
                                i,
                                16.0,
                                ui.text_dim,
                                Node {
                                    max_width: Val::Px(VALUE_MAX_PX),
                                    ..default()
                                },
                                Justify::Right,
                            ),
                        ));
                    });
                }
            });
        });
}

/// Paints the screen every frame from state: blank/hidden when closed, full
/// content when open (child mutation only — wasm rule, see `subs.rs`). The
/// root dims to a translucent scrim and the card goes opaque while open so
/// the settings content fully occludes the menu behind it (the menu has no
/// 3D backdrop the way gameplay does, so the overlay must paint its own).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn paint_settings_screen(
    open: Res<SettingsOpen>,
    cursor: Res<SettingsCursorRow>,
    settings: Res<Settings>,
    controllers: Res<Controllers>,
    theme: Res<Theme>,
    // Optional so the screen still builds in a harness without
    // `QualityPlugin`; the real app always has it.
    quality: Option<Res<ActiveQuality>>,
    forced: Option<Res<ForcedTier>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    device: Res<ActiveDevice>,
    mut roots: Query<
        (&mut BackgroundColor, &mut Visibility),
        (With<SettingsUi>, Without<SettingsCard>),
    >,
    mut cards: Query<(&mut BackgroundColor, &mut BorderColor), With<SettingsCard>>,
    mut title: Query<
        (&mut Text, &mut TextColor),
        (
            With<SettingsTitle>,
            Without<SettingsRowLabel>,
            Without<SettingsRowText>,
        ),
    >,
    mut labels: Query<
        (&SettingsRowIndex, &mut Text, &mut TextColor),
        (
            With<SettingsRowLabel>,
            Without<SettingsTitle>,
            Without<SettingsRowText>,
        ),
    >,
    mut values: Query<
        (&SettingsRowIndex, &mut Text),
        (
            With<SettingsRowText>,
            Without<SettingsTitle>,
            Without<SettingsRowLabel>,
        ),
    >,
) {
    let Ok((mut title_text, mut title_color)) = title.single_mut() else {
        return;
    };
    // Everything this system writes derives from exactly these seven
    // resources (`ActiveDevice` for the CLOSE hint, `Controllers` for the resolved touch owner — its write is
    // guarded, so its tick flips only on real ownership changes; the
    // window's scale factor only feeds the GRAPHICS row's "% res", which
    // refreshes on the next edit or reopen), so one
    // early-return covers the ~100% common frame; `KeepAliveUi` on the root
    // and card keeps their wasm extraction alive (the 2026-08-27 bisect)
    // without per-frame repaints here.
    if !(open.is_changed()
        || cursor.is_changed()
        || settings.is_changed()
        || controllers.is_changed()
        || theme.is_changed()
        || quality.as_ref().is_some_and(Res::is_changed)
        || device.is_changed())
    {
        return;
    }
    let ui = &theme.ui;
    if !open.0 {
        for (mut bg, mut visibility) in &mut roots {
            bg.set_if_neq(BackgroundColor(hidden_tint(ui.panel_bg)));
            visibility.set_if_neq(Visibility::Hidden);
        }
        for (mut bg, mut border) in &mut cards {
            bg.set_if_neq(BackgroundColor(hidden_tint(ui.panel_bg)));
            border.set_if_neq(BorderColor::all(hidden_tint(ui.panel_border)));
        }
        // Compare-before-write: an unconditional write would dirty every
        // Text each frame (MainMenu is the boot state), re-shaping ~20
        // strings per tick for a screen that isn't even open.
        set_text_if_neq(&mut title_text, "");
        for (_, mut text, _) in &mut labels {
            set_text_if_neq(&mut text, "");
        }
        for (_, mut text) in &mut values {
            set_text_if_neq(&mut text, "");
        }
        return;
    }
    for (mut bg, mut visibility) in &mut roots {
        bg.set_if_neq(BackgroundColor(ui.panel_bg.with_alpha(0.9)));
        visibility.set_if_neq(Visibility::Inherited);
    }
    for (mut bg, mut border) in &mut cards {
        // Theme panel colours carry their own translucency (~0.85 alpha) for
        // layering over the 3D field; here the menu sits directly behind, so
        // the card must be fully opaque or its text collides with the menu's.
        bg.set_if_neq(BackgroundColor(ui.panel_bg.with_alpha(1.0)));
        border.set_if_neq(BorderColor::all(ui.panel_border));
    }
    set_text_if_neq(&mut title_text, "SETTINGS");
    set_color_if_neq(&mut title_color, ui.accent);
    for (label, mut text, mut color) in &mut labels {
        // No cursor on touch: a finger taps rows directly, and a ">" left
        // on the last-tapped row read as a controller focus nobody has.
        let focused = *device != ActiveDevice::Touch && cursor.0 == label.0;
        let marker = if focused { "> " } else { "  " };
        let want = format!("{marker}{}", ROW_LABELS[label.0]);
        set_text_if_neq(&mut text, &want);
        let want_color = if focused { ui.accent } else { ui.text_primary };
        set_color_if_neq(&mut color, want_color);
    }
    for (row, mut text) in &mut values {
        let want = match row.0 {
            // The touch scheme owning P1's style — by the SAME predicate
            // `style_for` applies (resolved owner + scheme), so this row
            // can never claim an override the adapter isn't applying
            // (e.g. on a desktop where no touchscreen was ever seen).
            ROW_P1_STYLE => {
                match batting::touch_style_override(Team::Home, &controllers, &settings) {
                    Some(style) => format!("{} [set by TOUCH SWING row]", style.label()),
                    None => settings.batting_style[0].label().to_string(),
                }
            }
            ROW_P2_STYLE => settings.batting_style[1].label().to_string(),
            ROW_TOUCH => settings.touch_scheme.label().to_string(),
            ROW_FIELDING => settings.fielding.label().to_string(),
            ROW_RUNNING => settings.running.label().to_string(),
            ROW_TRAIL => settings.pitch_trail.label().to_string(),
            ROW_TRAIL_COLOR => settings.trail_color.label().to_string(),
            ROW_REDUCE_MOTION => on_off(settings.reduce_motion).to_string(),
            ROW_CAMERA_STYLE => settings.camera_style.label().to_string(),
            ROW_SHAKE if settings.reduce_motion => "Off (reduce motion)".to_string(),
            ROW_SHAKE => settings.camera_shake.label().to_string(),
            ROW_DUEL_FOV => match settings.duel_fov {
                0 => "As authored".to_string(),
                d => format!("{d:+} deg"),
            },
            ROW_REPLAYS => settings.replays.label().to_string(),
            // The zone overlay was persisted but reachable only via the
            // undiscoverable Z on the pause board (TODO 79).
            ROW_STRIKE_ZONE => on_off(settings.show_strike_zone).to_string(),
            // Headless (no window) reads as 1x.
            ROW_GRAPHICS => match &quality {
                // A launch-forced tier (`?quality=`) ignores this row for
                // the run; say so rather than look dead when cycled.
                Some(q) if forced.as_ref().is_some_and(|f| f.0.is_some()) => format!(
                    "{} (forced this run)",
                    q.describe(windows.single().map_or(1.0, Window::scale_factor))
                ),
                Some(q) => q.describe(windows.single().map_or(1.0, Window::scale_factor)),
                None => settings.graphics.label().to_string(),
            },
            ROW_VOLUME => format!("{:.0}%", settings.volume * 100.0),
            // The active device's close controls only.
            ROW_CLOSE => match *device {
                ActiveDevice::Keyboard => "Enter / Esc",
                ActiveDevice::Gamepad => "A / B",
                ActiveDevice::Touch => "tap",
            }
            .to_string(),
            // Loud, not silent: a newly appended row without a paint arm
            // must fail here, not render CLOSE's hint text.
            row => unreachable!("unpainted settings row {row}"),
        };
        set_text_if_neq(&mut text, &want);
    }
}

/// **S** / gamepad **Select** toggles the screen open/closed; **Esc** /
/// gamepad **East** (B) closes it while open — B is "back", as on every
/// console menu. `Select` is also `game::camera`'s duel-view toggle — no
/// clash: that runs only in `Playing`. Over a paused game (opened from the
/// pause menu) the screen only closes here: **S** is player one's aim key,
/// and must not pop the screen open under a resting thumb.
pub(super) fn toggle_settings(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    // Optional: bare harnesses run this screen without the game's states.
    state: Option<Res<State<GameState>>>,
    mut open: ResMut<SettingsOpen>,
    mut cursor: ResMut<SettingsCursorRow>,
) {
    // The key-path parking site: while the screen is CLOSED — however it
    // closed, this system or the CLOSE row or Esc — the cursor rests at the
    // top, so a reopen can never start on CLOSE, where the first edit press
    // would instantly dismiss the screen. The `!open.0` gate is load-bearing
    // (an unconditional park here re-parks the cursor every OPEN frame too,
    // making every row below the first unreachable). Parking BEFORE the
    // toggle below keeps the invariant airtight for a same-frame S reopen;
    // the ONE open path this system never sees closed is the menu's "S
    // Settings" tap (`menu_tap` runs before this chain), which parks at its
    // own open site.
    if !open.0 {
        SettingsCursorRow::park(&mut cursor);
    }
    let on_menu = state.is_none_or(|s| *s.get() == GameState::MainMenu);
    let toggle_pressed = on_menu
        && (keyboard.just_pressed(KeyCode::KeyS)
            || pads.iter().any(|p| p.just_pressed(GamepadButton::Select)));
    let close_pressed = keyboard.just_pressed(KeyCode::Escape)
        || pads.iter().any(|p| p.just_pressed(GamepadButton::East));
    if toggle_pressed {
        if open.0 {
            open.0 = false;
        } else {
            open_settings(&mut open, &mut cursor);
        }
    } else if open.0 && close_pressed {
        open.0 = false;
    }
}

/// Cycles one settings row. Shared by the arrow-key path (`wrap_volume`
/// false — Right clamps at full, Left goes down) and the tap path
/// (`wrap_volume` true — taps can only go "right", so full wraps to mute);
/// the CLOSE pseudo-row closes the screen instead of editing anything.
/// `p1_style_overridden` is [`batting::touch_style_override`]'s verdict,
/// threaded in so this pure fn stays resource-free.
fn cycle_row(
    row: usize,
    right: bool,
    wrap_volume: bool,
    p1_style_overridden: bool,
    settings: &mut Settings,
    open: &mut SettingsOpen,
) {
    match row {
        // While the touch scheme owns P1's style (same predicate the
        // adapter applies) the stored value is dormant and the row displays
        // the scheme's effective style — editing the hidden value would
        // cycle state the player can't see.
        ROW_P1_STYLE if p1_style_overridden => {}
        ROW_P1_STYLE | ROW_P2_STYLE => {
            // Row → slot mapped explicitly: indexing by `row` worked only
            // because these consts happen to be 0 and 1 — a row inserted
            // above them would renumber the consts and turn this into an
            // out-of-bounds panic (or a wrong-player edit) with no compile
            // error and no test failure.
            let slot = usize::from(row == ROW_P2_STYLE);
            let s = settings.batting_style[slot];
            settings.batting_style[slot] = if right { s.next() } else { s.prev() };
        }
        ROW_TOUCH => {
            let s = settings.touch_scheme;
            settings.touch_scheme = if right { s.next() } else { s.prev() };
        }
        ROW_FIELDING => {
            let f = settings.fielding;
            settings.fielding = if right { f.next() } else { f.prev() };
        }
        ROW_RUNNING => {
            let r = settings.running;
            settings.running = if right { r.next() } else { r.prev() };
        }
        ROW_TRAIL => {
            let s = settings.pitch_trail;
            settings.pitch_trail = if right { s.next() } else { s.prev() };
        }
        ROW_TRAIL_COLOR => {
            let c = settings.trail_color;
            settings.trail_color = if right { c.next() } else { c.prev() };
        }
        ROW_REDUCE_MOTION => settings.reduce_motion = !settings.reduce_motion,
        // Reduce motion stills the camera whatever the shake row says, and
        // the row shows that: cycling the hidden value would look dead.
        ROW_CAMERA_STYLE => {
            let c = settings.camera_style;
            settings.camera_style = if right { c.next() } else { c.prev() };
        }
        ROW_SHAKE if settings.reduce_motion => {}
        ROW_SHAKE => {
            let s = settings.camera_shake;
            settings.camera_shake = if right { s.next() } else { s.prev() };
        }
        ROW_DUEL_FOV => {
            settings.duel_fov = crate::game::settings::cycle_duel_fov(settings.duel_fov, right);
        }
        ROW_REPLAYS => {
            let r = settings.replays;
            settings.replays = if right { r.next() } else { r.prev() };
        }
        ROW_STRIKE_ZONE => settings.show_strike_zone = !settings.show_strike_zone,
        ROW_GRAPHICS => {
            let q = settings.graphics;
            settings.graphics = if right { q.next() } else { q.prev() };
        }
        ROW_VOLUME => {
            settings.volume = if right {
                if wrap_volume && settings.volume >= 0.999 {
                    0.0
                } else {
                    (settings.volume + 0.1).min(1.0)
                }
            } else {
                (settings.volume - 0.1).max(0.0)
            };
        }
        ROW_CLOSE => open.0 = false,
        // Loud like the paint arm's `unreachable!`: a newly appended row
        // without a cycle arm must fail here, not ship a row that renders
        // perfectly and silently ignores every tap and keypress.
        row => unreachable!("uncycled settings row {row}"),
    }
}

/// Up/Down (arrows, D-pad or left stick) move the row cursor; Left/Right
/// cycle the row's value or nudge the volume (±0.1, clamped); **A** /
/// Enter steps the row forward like a tap (volume wraps, CLOSE closes).
/// No-op while the screen is closed.
#[allow(clippy::too_many_arguments)]
pub(super) fn edit_settings(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<(Entity, &Gamepad)>,
    controllers: Res<Controllers>,
    mut latch: Local<StickLatch>,
    mut was_open: Local<bool>,
    mut open: ResMut<SettingsOpen>,
    mut cursor: ResMut<SettingsCursorRow>,
    mut settings: ResMut<Settings>,
) {
    // Read every frame so the stick latch tracks even while closed.
    let mut nav = menu_nav(&keyboard, &pads, &mut latch);
    let just_opened = !*was_open;
    *was_open = open.0;
    if !open.0 {
        return;
    }
    // The menu's cursor **A** on "Settings" opens this screen earlier in
    // the same frame; that press must not also edit the parked row.
    if just_opened {
        nav.confirm = false;
    }
    if nav.up {
        cursor.0 = cursor.0.checked_sub(1).unwrap_or(ROW_LABELS.len() - 1);
    }
    if nav.down {
        cursor.0 = (cursor.0 + 1) % ROW_LABELS.len();
    }
    if !(nav.left || nav.right || nav.confirm) {
        return;
    }
    cycle_row_tracked(
        cursor.0,
        nav.right || nav.confirm,
        nav.confirm,
        &controllers,
        &mut settings,
        &mut open,
    );
    // A close via the CLOSE row needs no handling here: `toggle_settings`
    // (first in the chain) parks the cursor whenever the screen is closed.
}

/// Runs [`cycle_row`] while keeping change detection honest: the `ResMut`s
/// are only marked changed when the row actually edited them — otherwise a
/// tap on CLOSE (or a Left on already-muted volume) would trigger
/// `persist_settings`' store write for an interaction that changed nothing.
/// Works on plain clones and commits via `set_if_neq`, Bevy's purpose-built
/// change-honest write.
fn cycle_row_tracked(
    row: usize,
    right: bool,
    wrap_volume: bool,
    controllers: &Controllers,
    settings: &mut ResMut<Settings>,
    open: &mut ResMut<SettingsOpen>,
) {
    // The P1-row lock verdict is computed HERE, not by callers: a third
    // edit path that forgot the two-line preamble would pass `false` and
    // silently edit the dormant hidden value the guard exists to protect.
    let overridden = batting::touch_style_override(Team::Home, controllers, settings).is_some();
    let mut next_settings = (**settings).clone();
    let mut next_open = **open;
    cycle_row(
        row,
        right,
        wrap_volume,
        overridden,
        &mut next_settings,
        &mut next_open,
    );
    settings.set_if_neq(next_settings);
    open.set_if_neq(next_open);
}

/// The touch/mouse path: tapping a row selects it and cycles it forward
/// (the CLOSE row closes the screen). Runs only while the screen is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn tap_settings_row(
    rows: Query<(Entity, &SettingsRowIndex, &ComputedNode, &UiGlobalTransform), With<Button>>,
    interactions: Query<&Interaction, (Changed<Interaction>, With<Button>)>,
    touches: Res<Touches>,
    ui_scale: Res<UiScale>,
    mouse: Res<ButtonInput<MouseButton>>,
    controllers: Res<Controllers>,
    mut open: ResMut<SettingsOpen>,
    mut cursor: ResMut<SettingsCursorRow>,
    mut settings: ResMut<Settings>,
) {
    if !open.0 {
        return;
    }
    // O(1) early-out on the no-input frame — an open screen is mostly
    // being read, and the 18 per-row lookups below can only act when an
    // edge or a pointer press exists.
    if interactions.is_empty() && !crate::game::input::pointer_pressed(&touches, &mouse) {
        return;
    }
    for (entity, index, node, transform) in &rows {
        if !crate::game::input::button_pressed(
            &interactions,
            entity,
            &touches,
            &mouse,
            crate::game::input::node_screen_rect(node, transform, &ui_scale),
        ) {
            continue;
        }
        let row = index.0;
        // Guarded like `park`: an unconditional write dirties the tick that
        // `paint_settings_screen`'s gate reads, re-shaping every row's text
        // on a repeat tap of the row the cursor already sits on.
        if cursor.0 != row {
            cursor.0 = row;
        }
        cycle_row_tracked(row, true, true, &controllers, &mut settings, &mut open);
        // Stop — ONE activation per frame, the rule `menu_tap` already
        // states: falling through made a multi-touch frame (two fingers
        // landing in one batch) apply several row edits in query — i.e.
        // spawn — order, so a stray second hit cycled a value nobody chose,
        // or edited a screen that the CLOSE row had just shut.
        // (`toggle_settings` parks the cursor for the close, like every
        // other close path.)
        return;
    }
}

/// Safety-net reset for leaving `MainMenu`: see the `OnExit` registration.
/// Writes conditionally — `SettingsOpen`'s change tick gates the settings
/// paint, and a defensive no-op write on every game start would dirty it
/// for nothing.
pub(super) fn close_settings_on_exit(
    mut open: ResMut<SettingsOpen>,
    mut cursor: ResMut<SettingsCursorRow>,
) {
    if open.0 {
        open.0 = false;
    }
    SettingsCursorRow::park(&mut cursor);
}

#[cfg(test)]
#[path = "screen.test.rs"]
mod tests;
