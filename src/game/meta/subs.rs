//! Pause — stop the game between plays: resume, look up the controls, work
//! the bench, change a setting, or quit.
//!
//! **Esc / P** (or a gamepad's Start, or the touch pause button) pauses while
//! the ball is dead (waiting on a pitch, or in the result pause with the ball
//! back in hand) and resumes from any page. The pause opens on a short menu
//! ([`PausePage::Menu`]): RESUME, CONTROLS, SUBSTITUTIONS, SETTINGS and QUIT
//! TO MENU, worked with Up/Down + Enter, the D-pad + A, or a tap.
//!
//! - **Controls** lists what each action is bound to on the device in use
//!   (and only that device), grouped by what the player is doing.
//! - **Substitutions** is the bench board: pick a lineup slot (Up/Down), pick
//!   a bench player (Left/Right), swap them in (Enter), switch which team
//!   you're managing (T). Substitutions rewrite [`Rosters`], which the
//!   jerseys and the duel HUD pick up on the next frame.
//! - **Settings** opens the same settings screen the main menu has, over the
//!   paused game; closing it returns to the pause menu.
//!
//! Gameplay systems all gate on `GameState::Playing`, so the world freezes
//! underneath.
//!
//! The board obeys the wasm/WebGL2 UI rule (see CLAUDE.md): its root is
//! spawned *painted* with the rest of the game UI at game start (hidden
//! behind [`hidden_tint`]) and every page is shown by mutating the text of
//! lines spawned then — never despawned or respawned mid-session. A line
//! with no text has no size, so a page is simply the lines that have words.

use bevy::prelude::*;

use bevy::window::{WindowFocused, WindowOccluded};

use crate::game::ball::{Baseball, InFlight};
use crate::game::flow::{BannerTone, Phase, Play, PlayBanner};
use crate::game::input::{ActiveDevice, Controllers};
use crate::game::roster::{Rosters, TeamRoster};
use crate::game::rules::LINEUP_SIZE;
use crate::game::settings::{Settings, SettingsCursorRow, SettingsOpen};
use crate::game::theme::{Theme, UiTheme};
use crate::game::ui::{
    KeepAliveUi, OverlayPaint, hidden_tint, overlay_card, overlay_root, set_color_if_neq,
    set_text_if_neq, z,
};
use crate::game::{GameConfig, GameMode, GameState, GameplayEntity, ScoreBoard, Team};

/// Marker for the board's overlay root (full-screen dim).
#[derive(Component)]
struct SubsUi;

/// Marker for the board's inner card.
#[derive(Component)]
struct SubsCard;

/// Marker for the controls page's table (the block of rows inside the
/// pause card). Painted with the card's colour while the page is up and
/// hidden-tinted otherwise, so `tests/e2e/pause_subs.rs` can tell from its
/// alpha whether the controls are on screen.
#[derive(Component)]
pub struct ControlsDialog;

/// One line of the controls page: what the player wants to do, and what
/// does it on each device. A row whose `action` is all the row has (every
/// binding empty) is a group heading. A row with no binding for the device
/// in use is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ControlRow {
    pub action: &'static str,
    /// Player one's keys, and player two's.
    pub keys: [&'static str; 2],
    pub pad: &'static str,
    pub touch: &'static str,
}

const fn heading(action: &'static str) -> ControlRow {
    ControlRow {
        action,
        keys: ["", ""],
        pad: "",
        touch: "",
    }
}

const fn control(
    action: &'static str,
    p1: &'static str,
    p2: &'static str,
    pad: &'static str,
    touch: &'static str,
) -> ControlRow {
    ControlRow {
        action,
        keys: [p1, p2],
        pad,
        touch,
    }
}

/// Every control in the game, in the order a player meets them. The one
/// in-game reference: keep it in step with `input.rs` and `touch/buttons.rs`.
#[rustfmt::skip]
pub(crate) const CONTROLS: &[ControlRow] = &[
    heading("PITCHING"),
    control("Pick the pitch and aim", "W A S D", "Arrows", "Left stick", "Drag"),
    control("Throw it", "Space", "Right Ctrl or Right Alt", "A", "Second finger"),
    control("Pick off a runner", "E", "Right Shift", "B", "PICK OFF button"),
    control("Intentional walk", "Q", "/", "Y", "WALK button"),
    heading("BATTING"),
    control("Swing", "Space", "Right Ctrl or Right Alt", "A", "Your touch swing"),
    control("Aim the swing", "W A S D", "Arrows", "Left stick", ""),
    control("Square to bunt", "Q", "/", "Y", "BUNT button"),
    control("Steal", "E", "Right Shift", "B", "STEAL button"),
    control("Stretch the lead", "Hold S", "Hold Down", "Hold stick down", ""),
    heading("FIELDING"),
    control("Run the fielder", "W A S D", "Arrows", "Left stick", "Drag"),
    control("Dive or leap", "Space", "Right Ctrl or Right Alt", "A", "DIVE button"),
    control("Throw to a base", "Aim at it + Space", "Aim at it + Right Ctrl", "Aim at it + A", "Tap the base button"),
    control("Harder throw (Manual)", "Hold Space", "Hold Right Ctrl", "Hold A", ""),
    control("Switch fielder or hit the cutoff", "Q", "/", "Y", "SWITCH button"),
    heading("RUNNING, BALL IN PLAY"),
    control("Send or hold the batter", "S or W", "Down or Up", "Stick down or up", ""),
    control("Send the lead runner", "E", "Right Shift", "B", "SEND button"),
    control("Hold the lead runner", "Q", "/", "Y", "HOLD button"),
    heading("ANY TIME"),
    control("Pause", "Esc or P", "Esc or P", "Start", "II button"),
    control("Change the at-bat view", "V", "V", "", ""),
    control("Free camera", "C", "C", "Select", ""),
];

/// What the controls page shows for `row` on `device`: the action and its
/// binding, or `None` when the device has no way to do it. On a keyboard
/// shared by two players both players' keys are listed.
pub(crate) fn control_line(
    row: &ControlRow,
    device: ActiveDevice,
    two_players: bool,
) -> Option<(&'static str, String)> {
    let is_heading = row.keys == ["", ""] && row.pad.is_empty() && row.touch.is_empty();
    if is_heading {
        return Some((row.action, String::new()));
    }
    let binding = match device {
        ActiveDevice::Keyboard if two_players && row.keys[0] != row.keys[1] => {
            format!("{}   |   {}", row.keys[0], row.keys[1])
        }
        ActiveDevice::Keyboard => row.keys[0].to_string(),
        ActiveDevice::Gamepad => row.pad.to_string(),
        ActiveDevice::Touch => row.touch.to_string(),
    };
    (!binding.is_empty()).then_some((row.action, binding))
}

/// Bench players get one tappable line each, up to this many; a longer
/// bench's extras stay reachable with Left/Right.
const BENCH_SLOTS: usize = 8;

/// One line of the board, painted by [`update_board`].
#[derive(Component)]
struct SubsLine(SubsLineKind);

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubsLineKind {
    Title,
    /// One row of the pause menu ([`MENU_ROWS`]); the quit row is [`Self::Quit`].
    MenuRow(usize),
    LineupHeader,
    Row(usize),
    BenchHeader,
    /// One bench player, tappable to pick them.
    BenchSlot(usize),
    /// The tappable swap row: puts the picked bench player in the picked
    /// slot (Enter / A on the keyboard and pad).
    Swap,
    /// The action column of controls row `i` ([`CONTROLS`]).
    ControlAction(usize),
    /// Its binding on the device in use.
    ControlBinding(usize),
    /// The tappable way back to the pause menu from a page.
    Back,
    /// The pause menu's last row, tappable — without it a touch-only player could pause
    /// and resume but never leave a game (Q/East are unreachable by touch).
    Quit,
    Hint,
}

/// Marker for the quit row's `Interaction` query ([`tap_quit_row`]). Serves
/// the mouse too, for free. Blanked text collapses the row to zero size
/// while the board is hidden, so it can never be an invisible tap target.
#[derive(Component)]
struct SubsQuitButton;

/// What the pause card is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PausePage {
    /// The short list the pause opens on.
    #[default]
    Menu,
    Controls,
    Subs,
}

/// The pause menu's rows above QUIT TO MENU, in order. The quit row is the
/// one after them ([`QUIT_ROW`]).
const MENU_ROWS: [&str; 4] = ["RESUME", "CONTROLS", "SUBSTITUTIONS", "SETTINGS"];
const ROW_RESUME: usize = 0;
const ROW_CONTROLS: usize = 1;
const ROW_SUBS: usize = 2;
const ROW_SETTINGS: usize = 3;
const QUIT_ROW: usize = MENU_ROWS.len();

/// The pause's cursor state.
#[derive(Resource)]
struct SubsMenu {
    page: PausePage,
    /// The pause menu's cursor (0..=[`QUIT_ROW`]).
    row: usize,
    team: Team,
    slot: usize,
    bench: usize,
    /// First Q/East press arms the quit-to-menu; the second confirms, any
    /// other board key cancels (TODO 65 — abandoning a game used to require
    /// playing it out or reloading).
    quit_armed: bool,
    /// True when the focus-loss watcher opened this pause (not the player):
    /// regaining focus then resumes automatically, unless the player has
    /// meanwhile touched the board (TODO 80).
    auto_paused: bool,
}

impl Default for SubsMenu {
    fn default() -> Self {
        Self {
            page: PausePage::Menu,
            row: 0,
            team: Team::Home,
            slot: 0,
            bench: 0,
            quit_armed: false,
            auto_paused: false,
        }
    }
}

/// One-frame pause/resume request from the touchscreen's pause button (set
/// by the `ui` touch overlay, consumed here) — routed through the same
/// [`pause_pressed`] gate as Esc/P/Start so the dead-ball rule, the
/// refused-press banner, and the resume path cover touch identically.
///
/// Staleness discipline: the setter is ordered before the consumers (see
/// [`PauseInputSet`]) and the flag is cleared on exiting either state the
/// setter runs in — unlike the `just_pressed` edges it rides beside, a
/// latch does not clear itself, and a tap surviving a state transition
/// would fire in the wrong state (e.g. instantly resuming an auto-pause).
#[derive(Resource, Default)]
pub struct PauseTapped(pub bool);

/// Change-honest consume: reads immutably, clears only when set. One body
/// for both consumers, so neither can forget the clear.
fn take_pause_tap(tapped: &mut ResMut<PauseTapped>) -> bool {
    let tap = tapped.0;
    if tap {
        tapped.0 = false;
    }
    tap
}

/// Label for the pause-consuming systems, so the overlay's `tap_pause` can
/// order itself before them (same-frame tap → same-frame evaluation).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PauseInputSet;

/// Cleared on leaving the setter states — see [`PauseTapped`].
fn clear_pause_tap(mut tapped: ResMut<PauseTapped>) {
    take_pause_tap(&mut tapped);
}

pub struct SubsPlugin;

impl Plugin for SubsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SubsMenu>()
            .init_resource::<PauseTapped>()
            .add_systems(crate::game::game_start(), spawn_board)
            // The setter (`ui::touch::tap_pause`) runs only in Playing and
            // Paused; clearing on exiting those two states covers every
            // possible leak path without a per-state registration to forget.
            .add_systems(OnExit(GameState::Playing), clear_pause_tap)
            .add_systems(OnExit(GameState::Paused), clear_pause_tap)
            .add_systems(
                Update,
                // Chained like the Paused-side pair below, and in this
                // order: both write `SubsMenu.auto_paused` (with opposite
                // values) and both bail on a pending transition, so on the
                // frame a player's pause press races an armed focus-loss
                // pause, the EXPLICIT pause must decide first — the other
                // order records it as automatic and the next refocus
                // silently resumes a game the player deliberately paused.
                (open_pause, auto_pause_on_focus_loss)
                    .chain()
                    .in_set(PauseInputSet)
                    .run_if(in_state(GameState::Playing)),
            )
            .add_systems(
                Update,
                // Chained: a board keypress claims the pause as manual and
                // cancels quit-arms BEFORE the auto-resume can yank the
                // board away — unordered, the pair raced on `NextState`.
                (board_controls, auto_resume_on_refocus)
                    .chain()
                    .in_set(PauseInputSet)
                    .run_if(in_state(GameState::Paused)),
            )
            .add_systems(
                Update,
                // Before the keyboard path so a same-frame tap+key resolves
                // deterministically (both mutate SubsMenu/NextState), and
                // after the chrome release pass — both write
                // `TouchGestures`, and release-then-bind is the coherent
                // order (unordered, the pair was a per-build tie-break).
                (tap_quit_row, tap_board)
                    .chain()
                    .before(PauseInputSet)
                    .after(crate::game::touch::paused_pause_region_taps)
                    .run_if(in_state(GameState::Paused)),
            )
            .add_systems(
                Update,
                // After every `SubsMenu` writer (the quit row is `.before`
                // the set, the rest are in it): the painters read what the
                // input systems decided, and unordered, whether the
                // [ TAP QUIT AGAIN TO CONFIRM ] prompt appeared on the
                // arming frame or one frame later was a per-build
                // tie-break — the class this repo pins with edges.
                update_board.after(PauseInputSet),
            );
    }
}

fn pause_pressed(keyboard: &ButtonInput<KeyCode>, pads: &Query<&Gamepad>, tapped: bool) -> bool {
    tapped
        || keyboard.just_pressed(KeyCode::Escape)
        || keyboard.just_pressed(KeyCode::KeyP)
        || pads.iter().any(|p| p.just_pressed(GamepadButton::Start))
}

/// The ball is dead enough to pause: between plays, and never while it is
/// still physically in flight (Rapier steps regardless of game state, so a
/// "paused" flying ball would keep moving under the board).
fn ball_is_dead(play: &Play, flying: &Query<(), (With<Baseball>, With<InFlight>)>) -> bool {
    matches!(play.phase, Phase::PrePitch | Phase::Result) && flying.is_empty()
}

/// Whose bench the substitutions page opens on: the side at bat when a
/// person runs it, otherwise the side a person does run (in a one-player
/// game the board used to open on the CPU's lineup whenever the CPU batted).
fn managing_team(score: &ScoreBoard, controllers: &Controllers) -> Team {
    let batting = score.batting_team();
    let human = |team| controllers.player_index(team).is_some();
    if human(batting) || !human(batting.other()) {
        batting
    } else {
        batting.other()
    }
}

/// Pauses only while the ball is truly dead; a refused press mid-play flashes
/// the banner so the Esc feels acknowledged rather than ignored.
#[allow(clippy::too_many_arguments)]
fn open_pause(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    play: Res<Play>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    flying: Query<(), (With<Baseball>, With<InFlight>)>,
    mut tapped: ResMut<PauseTapped>,
    mut menu: ResMut<SubsMenu>,
    mut banner: MessageWriter<PlayBanner>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Never clobber a transition already decided this frame (e.g. the
    // game-ending resolution setting GameOver). Checked BEFORE taking the
    // tap latch: the latch's whole point over a key edge is surviving to
    // evaluation, so a tap racing a decided transition defers a frame
    // instead of vanishing (if the transition leaves the setter states,
    // the `OnExit` `clear_pause_tap` retires it).
    if crate::game::transition_pending(&next_state) {
        return;
    }
    let tap = take_pause_tap(&mut tapped);
    if !pause_pressed(&keyboard, &pads, tap) {
        return;
    }
    if !ball_is_dead(&play, &flying) {
        banner.write(PlayBanner::new("PLAY IN PROGRESS", BannerTone::Info));
        return;
    }
    *menu = SubsMenu {
        team: managing_team(&score, &controllers),
        ..default()
    };
    (*next_state).set_if_neq(GameState::Paused);
}

/// Auto-pause when the player stops watching: the browser tab going hidden
/// (winit surfaces `visibilitychange` as `WindowOccluded`) or the window
/// losing focus. A loss mid-play arms a pending pause that lands at the first
/// dead-ball moment instead of freezing the clock under a live ball —
/// `Time<Virtual>` stays `juice`'s to dial. Regaining focus before that
/// moment disarms it: the player is back and watching.
#[allow(clippy::too_many_arguments)]
fn auto_pause_on_focus_loss(
    mut occluded: MessageReader<WindowOccluded>,
    mut focused: MessageReader<WindowFocused>,
    play: Res<Play>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    flying: Query<(), (With<Baseball>, With<InFlight>)>,
    mut pending: Local<bool>,
    mut menu: ResMut<SubsMenu>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    for ev in occluded.read() {
        *pending = ev.occluded;
    }
    for ev in focused.read() {
        *pending = !ev.focused;
    }
    if !*pending || !ball_is_dead(&play, &flying) {
        return;
    }
    if crate::game::transition_pending(&next_state) {
        return;
    }
    *pending = false;
    *menu = SubsMenu {
        team: managing_team(&score, &controllers),
        auto_paused: true,
        ..default()
    };
    (*next_state).set_if_neq(GameState::Paused);
}

/// The other half of the focus watcher (TODO 80): if the pause was the
/// watcher's own doing and the player never touched the board, focus coming
/// back resumes play — the player walked away and walked back, no input
/// owed. A board keypress (see [`board_controls`]) claims the pause as
/// manual and disarms this.
fn auto_resume_on_refocus(
    mut occluded: MessageReader<WindowOccluded>,
    mut focused: MessageReader<WindowFocused>,
    settings_open: Res<SettingsOpen>,
    mut menu: ResMut<SubsMenu>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    let mut regained = false;
    for ev in occluded.read() {
        if !ev.occluded {
            regained = true;
        }
    }
    for ev in focused.read() {
        if ev.focused {
            regained = true;
        }
    }
    if regained
        && menu.auto_paused
        && !settings_open.0
        && !crate::game::transition_pending(&next_state)
    {
        menu.auto_paused = false;
        (*next_state).set_if_neq(GameState::Playing);
    }
}

/// One press of a pause-menu row: resume, turn to a page, or open the
/// settings screen over the pause. The ONE encoding for Enter, gamepad A
/// and a tap (the quit row has its own, [`press_quit`]).
fn press_menu_row(
    row: usize,
    menu: &mut SubsMenu,
    next_state: &mut NextState<GameState>,
    settings_open: &mut SettingsOpen,
    settings_cursor: &mut ResMut<SettingsCursorRow>,
) {
    menu.row = row;
    match row {
        ROW_RESUME => {
            menu.quit_armed = false;
            next_state.set_if_neq(GameState::Playing);
        }
        ROW_CONTROLS => menu.page = PausePage::Controls,
        ROW_SUBS => menu.page = PausePage::Subs,
        ROW_SETTINGS => crate::game::settings::open_settings(settings_open, settings_cursor),
        _ => {}
    }
}

/// Keys and pad buttons while paused: the menu's cursor, the pages' own
/// keys, and the way back. The card repaints via change detection on
/// [`SubsMenu`] / [`Rosters`]; nothing is respawned.
#[allow(clippy::too_many_arguments)]
fn board_controls(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut tapped: ResMut<PauseTapped>,
    mut menu: ResMut<SubsMenu>,
    mut rosters: ResMut<Rosters>,
    mut settings: ResMut<Settings>,
    mut settings_open: ResMut<SettingsOpen>,
    mut settings_cursor: ResMut<SettingsCursorRow>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // A transition already decided this frame (the tappable quit row runs
    // first) must not be clobbered: without this, a same-frame pause press
    // turned a CONFIRMED quit back into a resume — the guard `open_pause`
    // carries for the same reason.
    if crate::game::transition_pending(&next_state) {
        return;
    }
    // The settings screen is up over the pause and owns every key (its own
    // systems run after this one and close it on Esc / B, which lands the
    // player back on the pause menu). The pause button closes it too, so a
    // tap there can never resume a game from under a screen still open.
    if settings_open.0 {
        if take_pause_tap(&mut tapped) {
            settings_open.0 = false;
        }
        menu.auto_paused = false;
        return;
    }
    // Any board keypress means the player is engaged with the pause —
    // claim it as manual so a focus flicker can't yank the board away
    // (see `auto_resume_on_refocus`, TODO 80).
    if menu.auto_paused
        && (keyboard.get_just_pressed().next().is_some()
            || pads.iter().any(|p| p.get_just_pressed().next().is_some()))
    {
        menu.auto_paused = false;
    }

    let tap = take_pause_tap(&mut tapped);
    if pause_pressed(&keyboard, &pads, tap) {
        menu.quit_armed = false;
        (*next_state).set_if_neq(GameState::Playing);
        return;
    }

    // Keyboard and gamepad drive the same cursor: D-pad mirrors the arrows,
    // South is Enter, East is back — Start resumes via `pause_pressed`
    // above. (Bindings are exercised headlessly only via keyboard; the pad
    // path needs a hardware pass.)
    let pad_pressed = |button: GamepadButton| pads.iter().any(|p| p.just_pressed(button));
    let confirm = keyboard.just_pressed(KeyCode::Enter) || pad_pressed(GamepadButton::South);
    let back = keyboard.just_pressed(KeyCode::Backspace) || pad_pressed(GamepadButton::East);
    let up = keyboard.just_pressed(KeyCode::ArrowUp) || pad_pressed(GamepadButton::DPadUp);
    let down = keyboard.just_pressed(KeyCode::ArrowDown) || pad_pressed(GamepadButton::DPadDown);
    let on_menu = menu.page == PausePage::Menu;

    // Quit to menu: Q from any page, or the menu's own quit row (Enter / A
    // on it; B on the menu, as "back out of the game"). The first press
    // arms, a second confirms, anything else below cancels the armed state
    // (TODO 65). The Paused → MainMenu teardown lives in `game::GamePlugin`.
    if keyboard.just_pressed(KeyCode::KeyQ)
        || (on_menu && (pad_pressed(GamepadButton::East) || (confirm && menu.row == QUIT_ROW)))
    {
        if on_menu {
            menu.row = QUIT_ROW;
        }
        press_quit(&mut menu, &mut next_state);
        return;
    }
    if menu.quit_armed
        && (keyboard.get_just_pressed().next().is_some()
            || pads.iter().any(|p| p.get_just_pressed().next().is_some()))
    {
        menu.quit_armed = false;
    }

    // Z toggles the strike-zone overlay for everyone, persisted like any
    // other setting — a shortcut for the settings screen's STRIKE ZONE row.
    if keyboard.just_pressed(KeyCode::KeyZ) {
        settings.show_strike_zone = !settings.show_strike_zone;
    }

    match menu.page {
        PausePage::Menu => {
            let rows = QUIT_ROW + 1;
            if up {
                menu.row = (menu.row + rows - 1) % rows;
            }
            if down {
                menu.row = (menu.row + 1) % rows;
            }
            if confirm {
                let row = menu.row;
                press_menu_row(
                    row,
                    &mut menu,
                    &mut next_state,
                    &mut settings_open,
                    &mut settings_cursor,
                );
            }
        }
        PausePage::Controls => {
            if back || confirm {
                menu.page = PausePage::Menu;
            }
        }
        PausePage::Subs => {
            if back {
                menu.page = PausePage::Menu;
                return;
            }
            let lineup_len = rosters.team(menu.team).lineup.len();
            let bench_len = rosters.team(menu.team).bench.len().max(1);
            if up {
                menu.slot = (menu.slot + lineup_len - 1) % lineup_len;
            }
            if down {
                menu.slot = (menu.slot + 1) % lineup_len;
            }
            if keyboard.just_pressed(KeyCode::ArrowLeft) || pad_pressed(GamepadButton::DPadLeft) {
                menu.bench = (menu.bench + bench_len - 1) % bench_len;
            }
            if keyboard.just_pressed(KeyCode::ArrowRight) || pad_pressed(GamepadButton::DPadRight) {
                menu.bench = (menu.bench + 1) % bench_len;
            }
            if keyboard.just_pressed(KeyCode::KeyT) || pad_pressed(GamepadButton::North) {
                menu.team = menu.team.other();
                menu.slot = 0;
                menu.bench = 0;
            }
            if confirm {
                let bench = menu.bench;
                let slot = rosters.team(menu.team).batting_index(menu.slot as u32 + 1);
                rosters.team_mut(menu.team).substitute(slot, bench);
            }
        }
    }
}

/// One quit press: arm on the first, confirm on the second. The ONE
/// encoding for Q, gamepad East, and the tappable quit row — the
/// `pause_pressed`/`take_pause_tap` precedent one screen up: a step added
/// to quitting (a banner, a breadcrumb) can never reach one input path and
/// miss the other.
fn press_quit(menu: &mut SubsMenu, next_state: &mut NextState<GameState>) {
    // Structural, not by-ordering: every `NextState` writer that can race
    // another carries the decided-transition guard, and putting it inside
    // the shared body means neither quit path can ever forget it.
    if crate::game::transition_pending(next_state) {
        return;
    }
    if menu.quit_armed {
        (*next_state).set_if_neq(GameState::MainMenu);
    } else {
        menu.quit_armed = true;
    }
}

/// The touch/mouse path to quitting: taps on the board's quit row follow
/// the same arm-then-confirm flow as Q/East in [`board_controls`], and a
/// touchdown anywhere OFF the row cancels an armed quit exactly as any
/// other key cancels an armed Q — without it, a touch-only player who
/// accidentally armed had no way to back out (their next quit-row tap,
/// however much later, confirmed).
#[allow(clippy::too_many_arguments)]
fn tap_quit_row(
    interactions: Query<&Interaction, (Changed<Interaction>, With<SubsQuitButton>)>,
    row_geometry: Query<(&ComputedNode, &UiGlobalTransform), With<SubsQuitButton>>,
    touches: Res<Touches>,
    ui_scale: Res<UiScale>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut gestures: ResMut<crate::game::touch::TouchGestures>,
    settings_open: Res<SettingsOpen>,
    mut menu: ResMut<SubsMenu>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Under the settings screen the row is not on screen (and on any page
    // but the menu it has no size): nothing to press.
    if settings_open.0 {
        return;
    }
    // The row accepts presses two ways: the bevy_ui `Interaction` edge
    // (mouse, single-finger holds), PLUS a raw hit-test of this frame's
    // touchdowns against the row's own laid-out rect — the same
    // multi-touch workaround the pause button carries, because bevy_ui
    // attributes multi-touch presses to the FIRST held finger (a
    // second-finger quit tap while the pause grip rests never reaches the
    // Button) and an instantaneous tap (down+up in one frame batch) never
    // becomes `Pressed` at all. Without the raw path, that instantaneous
    // confirm tap fell into the cancel branch below and DISARMED instead.
    // O(1) early-out on the no-input frame (in-body — `Changed` ticks
    // stay fresh), before any geometry work.
    if interactions.is_empty() && !crate::game::input::pointer_pressed(&touches, &mouse) {
        return;
    }
    // ONE scan (`touched_rect_ids` — the same containment body every
    // hit-test site shares): the accept test and the chrome binding see
    // identical fingers, or a press could be accepted whose finger is
    // never bound (the adoptable-stick class the binding exists to stop).
    // Quit-row fingers are chrome fingers — bound by id so a still-held
    // one crossing a resume can't become the stick.
    let mut touched_row = false;
    let mut claimed_elsewhere = false;
    if let Ok((node, transform)) = row_geometry.single() {
        for id in crate::game::input::touched_rect_ids(
            &touches,
            crate::game::input::node_screen_rect(node, transform, &ui_scale),
        ) {
            // A finger the pause claim already bound this frame belongs to
            // the pause button (it runs first, and since the button draws
            // ABOVE the board — tier 31 over 30 — it visually owns any
            // overlap with this row on narrow viewports): a resume tap
            // must not also arm, or worse confirm, a quit.
            if gestures.is_chrome_finger(id) {
                claimed_elsewhere = true;
                continue;
            }
            touched_row = true;
            gestures.bind_chrome_finger(id);
        }
    }
    // The `Interaction` half serves the mouse only (see
    // `input::mouse_pressed_on` for the attribution policy — here a
    // misattributed edge would arm, or worse CONFIRM, a quit nobody
    // made). Touch quits ride `touched_row` alone.
    let row_pressed =
        crate::game::input::mouse_pressed_on(&mouse, interactions.iter()) || touched_row;
    if !row_pressed {
        // Any press that is NOT a quit press cancels an armed quit — for
        // every pointing device this Button serves (the mouse got the row
        // "for free" and must get the cancel too, or an accidental click
        // makes the next quit click, however much later, a confirm).
        // EXCEPT a press the chrome above already claimed: it is not a
        // press "elsewhere", it is the pause button's. Cancelling on it
        // threw the arm away on the confirming tap when the two rects
        // overlap — the player pressed QUIT twice and kept playing.
        if menu.quit_armed
            && !claimed_elsewhere
            && crate::game::input::pointer_pressed(&touches, &mouse)
        {
            menu.quit_armed = false;
        }
        return;
    }
    // A tap is engagement — a focus flicker must not yank the board away
    // (the same claim every board keypress makes).
    menu.auto_paused = false;
    menu.row = QUIT_ROW;
    press_quit(&mut menu, &mut next_state);
}

/// The touch/mouse path through the rest of the board (the quit row has
/// its own, [`tap_quit_row`]): a starter's line picks the slot, a bench
/// player's line picks them, the swap row swaps, the lineup header switches
/// team, a pause-menu row does what Enter on it does, and the back row
/// returns to the menu — what the keys do in [`board_controls`]. Touch rides raw hit-tests and
/// the mouse rides `Interaction`, as on every tap surface
/// (`input::mouse_pressed_on`); one action per frame.
#[allow(clippy::too_many_arguments)]
fn tap_board(
    lines: Query<(Entity, &SubsLine, &ComputedNode, &UiGlobalTransform), With<Button>>,
    interactions: Query<&Interaction, (Changed<Interaction>, With<Button>)>,
    touches: Res<Touches>,
    mouse: Res<ButtonInput<MouseButton>>,
    ui_scale: Res<UiScale>,
    mut gestures: ResMut<crate::game::touch::TouchGestures>,
    mut menu: ResMut<SubsMenu>,
    mut rosters: ResMut<Rosters>,
    mut settings_open: ResMut<SettingsOpen>,
    mut settings_cursor: ResMut<SettingsCursorRow>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // O(1) early-out on the no-input frame, before any geometry work; a
    // quit or resume already decided this frame owns it; and under the
    // settings screen the card is not on screen.
    if (interactions.is_empty() && !crate::game::input::pointer_pressed(&touches, &mouse))
        || crate::game::transition_pending(&next_state)
        || settings_open.0
    {
        return;
    }
    for (entity, line, node, transform) in &lines {
        let rect = crate::game::input::node_screen_rect(node, transform, &ui_scale);
        // A finger the pause button (or the quit row) already bound is
        // theirs: on a narrow screen the button can overlap a board line.
        let finger = crate::game::input::touched_rect_ids(&touches, rect)
            .find(|&id| !gestures.is_chrome_finger(id));
        if finger.is_none()
            && !crate::game::input::mouse_pressed_on(
                &mouse,
                interactions.get(entity).ok().into_iter(),
            )
        {
            continue;
        }
        let roster = rosters.team(menu.team);
        // A line belongs to one page and has no size on the others, but a
        // frame-old rect can outlive a page turn: act only on this page's.
        let (on_menu, on_subs) = (menu.page == PausePage::Menu, menu.page == PausePage::Subs);
        match line.0 {
            SubsLineKind::MenuRow(i) if on_menu => press_menu_row(
                i,
                &mut menu,
                &mut next_state,
                &mut settings_open,
                &mut settings_cursor,
            ),
            SubsLineKind::Back if !on_menu => menu.page = PausePage::Menu,
            _ if !on_subs => continue,
            SubsLineKind::Row(i) if i < roster.lineup.len() => menu.slot = i,
            SubsLineKind::BenchSlot(i) if i < roster.bench.len() => menu.bench = i,
            SubsLineKind::Swap => {
                let bench = menu.bench;
                let slot = roster.batting_index(menu.slot as u32 + 1);
                rosters.team_mut(menu.team).substitute(slot, bench);
            }
            SubsLineKind::LineupHeader => {
                menu.team = menu.team.other();
                menu.slot = 0;
                menu.bench = 0;
            }
            // A blank line (past a short lineup or bench) has no size, so
            // only a stale frame could land here; nothing to do.
            _ => continue,
        }
        // Bound like the quit row's fingers, so one still held through
        // the resume can't be adopted as the stick.
        if let Some(id) = finger {
            gestures.bind_chrome_finger(id);
        }
        // Engagement, like any board keypress (see `auto_resume_on_refocus`).
        menu.auto_paused = false;
        return;
    }
}

/// The type size of the pause menu's rows, and the space above and below
/// each: together a row a thumb can hit.
const MENU_ROW_FONT_PX: f32 = 26.0;
const MENU_ROW_PAD_PX: f32 = 11.0;
/// The controls table's type size and the widest its binding column runs.
const CONTROL_FONT_PX: f32 = 16.0;
const CONTROL_BINDING_MAX_PX: f32 = 330.0;

/// How much room a shown line takes above and below its words (a line with
/// no words takes none, so the pages it is not on cost no height).
fn line_pad(kind: SubsLineKind) -> f32 {
    match kind {
        SubsLineKind::Title => 6.0,
        SubsLineKind::MenuRow(_) | SubsLineKind::Quit => MENU_ROW_PAD_PX,
        SubsLineKind::Back => 9.0,
        SubsLineKind::ControlAction(_) | SubsLineKind::ControlBinding(_) => 2.0,
        SubsLineKind::Hint => 6.0,
        _ => 3.0,
    }
}

/// Builds the board once at game start, hidden: every element painted with a
/// nonzero-alpha colour so the wasm extractor keeps it forever.
fn spawn_board(mut commands: Commands, theme: Res<Theme>) {
    let ui = &theme.ui;

    commands
        .spawn((
            SubsUi,
            KeepAliveUi,
            GameplayEntity,
            Visibility::Hidden,
            overlay_root(z::PAUSE, OverlayPaint::Hidden, ui),
        ))
        .with_children(|screen| {
            screen
                .spawn((SubsCard, KeepAliveUi, {
                    // No row gap: a shown line carries its own spacing
                    // ([`line_pad`]) and a blank one none, so the lines of
                    // the pages not on screen take no room at all.
                    let (mut node, bg, border) =
                        overlay_card(OverlayPaint::Hidden, Vec2::new(36.0, 24.0), 0.0, ui);
                    // A phone's width caps the card; long lines wrap.
                    node.max_width = Val::Percent(96.0);
                    (node, bg, border)
                }))
                .with_children(|card| {
                    // The ONE board-line bundle — every row (the tappable
                    // quit row included) spawns through it, so a styling or
                    // shared-component change can't miss one.
                    let line_bundle = |kind: SubsLineKind, size: f32| {
                        (
                            SubsLine(kind),
                            Text::new(""),
                            TextFont {
                                font_size: size,
                                ..default()
                            },
                            TextColor(ui.text_primary),
                        )
                    };
                    // The board lines a tap or click acts on (see
                    // `tap_board`): full card width, so a finger needn't
                    // land on the glyphs.
                    let tappable = |kind: SubsLineKind, size: f32| {
                        (
                            line_bundle(kind, size),
                            Button,
                            TextLayout::new_with_justify(Justify::Center),
                            Node {
                                align_self: AlignSelf::Stretch,
                                ..default()
                            },
                        )
                    };
                    card.spawn(line_bundle(SubsLineKind::Title, 30.0));

                    // ── The pause menu ──
                    for i in 0..MENU_ROWS.len() {
                        card.spawn(tappable(SubsLineKind::MenuRow(i), MENU_ROW_FONT_PX));
                    }
                    // Its last row, quit: a Button with its own tap system
                    // ([`tap_quit_row`]) for the arm-then-confirm flow.
                    card.spawn((
                        line_bundle(SubsLineKind::Quit, MENU_ROW_FONT_PX),
                        SubsQuitButton,
                        Button,
                        TextLayout::new_with_justify(Justify::Center),
                        Node {
                            align_self: AlignSelf::Stretch,
                            ..default()
                        },
                    ));

                    // ── The substitutions page ──
                    card.spawn(tappable(SubsLineKind::LineupHeader, 14.0));
                    for i in 0..LINEUP_SIZE as usize {
                        card.spawn(tappable(SubsLineKind::Row(i), 18.0));
                    }
                    card.spawn(line_bundle(SubsLineKind::BenchHeader, 14.0));
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        column_gap: Val::Px(14.0),
                        max_width: Val::Px(560.0),
                        ..default()
                    })
                    .with_children(|bench| {
                        for i in 0..BENCH_SLOTS {
                            bench.spawn((line_bundle(SubsLineKind::BenchSlot(i), 17.0), Button));
                        }
                    });
                    card.spawn(tappable(SubsLineKind::Swap, 16.0));

                    // ── The controls page: action left, binding right ──
                    card.spawn((
                        ControlsDialog,
                        KeepAliveUi,
                        Node {
                            align_self: AlignSelf::Stretch,
                            flex_direction: FlexDirection::Column,
                            ..default()
                        },
                        BackgroundColor(hidden_tint(ui.panel_bg)),
                    ))
                    .with_children(|table| {
                        for i in 0..CONTROLS.len() {
                            table
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    justify_content: JustifyContent::SpaceBetween,
                                    column_gap: Val::Px(28.0),
                                    ..default()
                                })
                                .with_children(|row| {
                                    row.spawn(line_bundle(
                                        SubsLineKind::ControlAction(i),
                                        CONTROL_FONT_PX,
                                    ));
                                    row.spawn((
                                        line_bundle(
                                            SubsLineKind::ControlBinding(i),
                                            CONTROL_FONT_PX,
                                        ),
                                        TextLayout::new_with_justify(Justify::Right),
                                        Node {
                                            max_width: Val::Px(CONTROL_BINDING_MAX_PX),
                                            ..default()
                                        },
                                    ));
                                });
                        }
                    });

                    card.spawn((
                        line_bundle(SubsLineKind::Hint, 13.0),
                        TextLayout::new_with_justify(Justify::Center),
                    ));
                    card.spawn(tappable(SubsLineKind::Back, 18.0));
                });
        });
}

/// Everything the card's wording depends on besides the cursor.
struct BoardFacts<'a> {
    roster: &'a TeamRoster,
    device: ActiveDevice,
    two_players: bool,
    ui: &'a UiTheme,
}

/// Paints the card while paused and blanks it (alpha kept nonzero) in every
/// other state — the show/hide-by-mutation pattern the HUD uses. Under the
/// settings screen (opened from the pause menu) the whole board steps
/// aside: its tier draws above the settings screen's.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_board(
    state: Res<State<GameState>>,
    menu: Res<SubsMenu>,
    rosters: Res<Rosters>,
    (config, settings_open): (Res<GameConfig>, Res<SettingsOpen>),
    theme: Res<Theme>,
    device: Res<ActiveDevice>,
    added: Query<(), Added<SubsLine>>,
    mut roots: Query<(&mut BackgroundColor, &mut Visibility), (With<SubsUi>, Without<SubsCard>)>,
    mut cards: Query<
        (&mut BackgroundColor, &mut BorderColor),
        (With<SubsCard>, Without<ControlsDialog>),
    >,
    mut tables: Query<
        &mut BackgroundColor,
        (With<ControlsDialog>, Without<SubsCard>, Without<SubsUi>),
    >,
    mut lines: Query<(&SubsLine, &mut Text, &mut TextColor, &mut Node)>,
) {
    let repaint = state.is_changed()
        || menu.is_changed()
        || rosters.is_changed()
        || settings_open.is_changed()
        || device.is_changed()
        || !added.is_empty();
    if !repaint {
        return;
    }
    let ui = &theme.ui;
    let visible = *state.get() == GameState::Paused && !settings_open.0;

    // Hidden by `Visibility` as well as by tint (TODO 97): the tinted card
    // read as a ghost outline wherever the hidden board overlapped a black
    // sky. Spawned hidden, shown here.
    for (mut bg, mut visibility) in &mut roots {
        bg.0 = if visible {
            ui.panel_bg.with_alpha(0.9)
        } else {
            hidden_tint(ui.panel_bg)
        };
        *visibility = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    for (mut bg, mut border) in &mut cards {
        if visible {
            bg.0 = ui.panel_bg;
            *border = BorderColor::all(ui.panel_border);
        } else {
            bg.0 = hidden_tint(ui.panel_bg);
            *border = BorderColor::all(hidden_tint(ui.panel_border));
        }
    }
    for mut bg in &mut tables {
        bg.0 = if visible && menu.page == PausePage::Controls {
            ui.panel_bg
        } else {
            hidden_tint(ui.panel_bg)
        };
    }

    let facts = BoardFacts {
        roster: rosters.team(menu.team),
        device: *device,
        two_players: config.mode == GameMode::TwoPlayers,
        ui,
    };
    for (line, mut text, mut color, mut node) in &mut lines {
        // One blanking path: hidden board, or a line with nothing to show
        // on this page.
        let shown = visible.then(|| board_line(line.0, &menu, &facts)).flatten();
        let pad = if shown.is_some() {
            UiRect::vertical(Val::Px(line_pad(line.0)))
        } else {
            UiRect::ZERO
        };
        if node.padding != pad {
            node.padding = pad;
        }
        // A blank `Text` still measures one line tall, so a line of a page
        // not on screen is pinned to no height: otherwise the three pages
        // stack and the card outgrows the window.
        let height = if shown.is_some() {
            Val::Auto
        } else {
            Val::Px(0.0)
        };
        if node.height != height {
            node.height = height;
        }
        let Some((value, tint)) = shown else {
            set_text_if_neq(&mut text, "");
            continue;
        };
        set_text_if_neq(&mut text, &value);
        set_color_if_neq(&mut color, tint);
    }
}

/// The text and colour one line shows, or `None` when it is blank: a line
/// of another page, or a row past the end of a short lineup.
///
/// Pure: every input is a value the caller already has, so the whole
/// pause's wording lives in one `match` a reader can check against the
/// screen — and the painter keeps exactly one blanking path.
fn board_line(kind: SubsLineKind, menu: &SubsMenu, facts: &BoardFacts) -> Option<(String, Color)> {
    let BoardFacts {
        roster,
        device,
        two_players,
        ui,
    } = *facts;
    let touch = device == ActiveDevice::Touch;
    let page = menu.page;
    // A cursor marker on the focused row; a finger needs none.
    let cursor = |on: bool, label: &str| match (touch, on) {
        (true, _) => label.to_string(),
        (false, true) => format!("> {label}  "),
        (false, false) => format!("  {label}  "),
    };
    let (value, tint) = match kind {
        SubsLineKind::Title => (
            match page {
                PausePage::Menu => "PAUSED",
                PausePage::Controls => "CONTROLS",
                PausePage::Subs => "SUBSTITUTIONS",
            }
            .to_string(),
            ui.accent,
        ),
        SubsLineKind::MenuRow(i) => {
            if page != PausePage::Menu {
                return None;
            }
            let on = i == menu.row && !touch;
            (
                cursor(on, MENU_ROWS.get(i)?),
                if on { ui.accent } else { ui.text_primary },
            )
        }
        SubsLineKind::Quit => {
            if page != PausePage::Menu {
                return None;
            }
            let on = menu.row == QUIT_ROW && !touch;
            if menu.quit_armed {
                (
                    if touch {
                        "TAP AGAIN TO QUIT"
                    } else {
                        "PRESS AGAIN TO QUIT"
                    }
                    .to_string(),
                    ui.tone_bad,
                )
            } else {
                (
                    cursor(on, "QUIT TO MENU"),
                    if on { ui.accent } else { ui.text_dim },
                )
            }
        }
        SubsLineKind::ControlAction(i) | SubsLineKind::ControlBinding(i) => {
            if page != PausePage::Controls {
                return None;
            }
            let (action, binding) = control_line(CONTROLS.get(i)?, device, two_players)?;
            let is_heading = binding.is_empty();
            match kind {
                SubsLineKind::ControlAction(_) if is_heading => (action.to_string(), ui.accent),
                SubsLineKind::ControlAction(_) => (action.to_string(), ui.text_dim),
                _ if is_heading => return None,
                _ => (binding, ui.text_primary),
            }
        }
        SubsLineKind::Back => {
            if page == PausePage::Menu {
                return None;
            }
            ("[ BACK ]".to_string(), ui.text_primary)
        }
        SubsLineKind::Hint => {
            let hint = match (page, device) {
                _ if menu.quit_armed => {
                    return Some((
                        // Device-complete: the row is tappable, and a
                        // touch-only player has no "other key" — any other
                        // tap cancels the same way.
                        "Quit to the menu? Do it again to confirm - anything else cancels"
                            .to_string(),
                        ui.tone_bad,
                    ));
                }
                (PausePage::Menu, ActiveDevice::Keyboard) => {
                    "Up/Down move   Enter choose   Esc or P resume"
                }
                (PausePage::Menu, ActiveDevice::Gamepad) => "D-pad move   A choose   Start resume",
                (PausePage::Menu, ActiveDevice::Touch) => "Tap a line   II resumes",
                (PausePage::Controls, ActiveDevice::Keyboard) if two_players => {
                    "Player one's keys  |  player two's      Backspace back   Esc resume"
                }
                (PausePage::Controls, ActiveDevice::Keyboard) => "Backspace back   Esc resume",
                (PausePage::Controls, ActiveDevice::Gamepad) => "B back   Start resume",
                (PausePage::Controls, ActiveDevice::Touch) => {
                    "Buttons show up in the lower right when they can be used"
                }
                (PausePage::Subs, ActiveDevice::Keyboard) => {
                    "Up/Down slot   Left/Right bench   Enter swap   T team   Backspace back"
                }
                (PausePage::Subs, ActiveDevice::Gamepad) => {
                    "D-pad slot and bench   A swap   Y team   B back"
                }
                (PausePage::Subs, ActiveDevice::Touch) => {
                    "Tap a starter, then a bench player, then SWAP"
                }
            };
            (hint.to_string(), ui.text_dim)
        }
        // Everything below is the substitutions page.
        _ if page != PausePage::Subs => return None,
        SubsLineKind::LineupHeader => (
            if touch {
                format!(
                    "{} LINEUP  (tap for {})",
                    menu.team.label(),
                    menu.team.other().label()
                )
            } else {
                format!("{} LINEUP", menu.team.label())
            },
            ui.text_dim,
        ),
        SubsLineKind::Row(i) => {
            // Rows run in batting order (`TeamRoster::batting_index`; the
            // pitcher bats ninth). Past the end of a short lineup: blank,
            // not an empty row.
            if i >= roster.lineup.len() {
                return None;
            }
            let player = roster.batting(i as u32 + 1);
            let selected = i == menu.slot;
            let marker = if selected { ">" } else { " " };
            (
                format!("{marker} {}. {} #{}", i + 1, player.name, player.number),
                if selected { ui.accent } else { ui.text_primary },
            )
        }
        SubsLineKind::BenchHeader => ("BENCH".to_string(), ui.text_dim),
        SubsLineKind::BenchSlot(i) => {
            // The first slot says so when there is nobody to bring in.
            let Some(player) = roster.bench.get(i) else {
                return (i == 0 && roster.bench.is_empty())
                    .then(|| ("(empty)".to_string(), ui.text_dim));
            };
            if i == menu.bench {
                (format!("[{} #{}]", player.name, player.number), ui.accent)
            } else {
                (
                    format!(" {} #{} ", player.name, player.number),
                    ui.text_primary,
                )
            }
        }
        SubsLineKind::Swap => {
            let (Some(incoming), Some(outgoing)) = (
                roster.bench.get(menu.bench),
                roster
                    .lineup
                    .get(roster.batting_index(menu.slot as u32 + 1)),
            ) else {
                return None;
            };
            (
                format!(
                    "[ SWAP IN {} #{} FOR {} #{} ]",
                    incoming.name, incoming.number, outgoing.name, outgoing.number
                ),
                ui.text_primary,
            )
        }
    };
    Some((value, tint))
}

#[cfg(test)]
#[path = "subs.test.rs"]
mod tests;
