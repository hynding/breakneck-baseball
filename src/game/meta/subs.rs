//! Pause & substitutions — stop the game between plays and work the bench.
//!
//! **Esc / P** (or a gamepad's Start) pauses while the ball is dead (waiting
//! on a pitch, or in the result pause with the ball back in hand) and brings
//! up the substitution board: pick a lineup slot (Up/Down), pick a bench
//! player (Left/Right), swap them in (Enter), switch which team you're
//! managing (T), and resume (Esc / P). Gameplay systems all gate on
//! `GameState::Playing`, so the world freezes underneath the board;
//! substitutions rewrite [`Rosters`], which the jerseys and the duel HUD
//! pick up on the next frame. Alongside the board sits a controls-help
//! dialog (the reference the old bottom-of-screen bar used to give during
//! play, moved here so it doesn't clutter every screenshot) — it carries no
//! state of its own and just mirrors the board's visibility.
//!
//! The board itself obeys the wasm/WebGL2 UI rule (see CLAUDE.md): its root
//! is spawned *painted* with the rest of the game UI at game start (hidden
//! behind [`hidden_tint`]) and shown/hidden by mutating the children of that
//! painted root — never despawned or respawned mid-session. The controls
//! dialog follows the exact same idiom.

use bevy::prelude::*;

use bevy::window::{WindowFocused, WindowOccluded};

use crate::game::ball::{Baseball, InFlight};
use crate::game::flow::{BannerTone, Phase, Play, PlayBanner};
use crate::game::input::ActiveDevice;
use crate::game::roster::{Rosters, TeamRoster};
use crate::game::rules::LINEUP_SIZE;
use crate::game::settings::Settings;
use crate::game::theme::{Theme, UiTheme};
use crate::game::ui::{
    KeepAliveUi, OverlayPaint, hidden_tint, overlay_card, overlay_root, set_text_if_neq, z,
};
use crate::game::{GameState, GameplayEntity, ScoreBoard, Team};

/// Marker for the board's overlay root (full-screen dim).
#[derive(Component)]
struct SubsUi;

/// Marker for the board's inner card.
#[derive(Component)]
struct SubsCard;

/// Marker for the controls-help dialog card, spawned alongside the
/// substitution board and shown/hidden with it (see the module docs and
/// `tests/e2e/pause_subs.rs`, which queries this to prove pause reveals it).
#[derive(Component)]
pub struct ControlsDialog;

/// The dialog's single text line.
#[derive(Component)]
struct ControlsText;

/// Same control reference the bottom-of-screen bar used to show during play,
/// now only surfaced while paused.
const CONTROLS_TEXT: &str = "P1: WASD + Space   P2: Arrows + Right-Ctrl   Pad: stick + A   \
     Pitch & Swing: A/Space   Fielding: aim steers, base dir + A/Space throws, Q / Slash / pad Y = switch fielder, or throw to the cutoff man   \
     Fielding, before he has it: A/Space = dive or leap. Manual: hold A/Space for a harder throw (green ring), too long is wild   \
     Running game: E / Right-Shift / pad B = pickoff (defense) or steal (offense); hold Down = stretch the lead   \
     Manager's call: Q / Slash / pad Y = square to bunt (offense) or intentional walk (defense)   \
     Ball in play (offense): Down = send batter, Up = hold him; E / Right-Shift / pad B = send lead runner (tag up), Q / Slash / pad Y = hold him   \
     Base running, Manual: base dir + send or hold picks the runner. Fielding, Manual: run into a runner to tag him   \
     Fielding / Base running: Auto, Assisted or Manual in Settings   Esc/P: Subs   C: Camera (orbit: Shift+move/QE, Shift+R reset)   V: At-bat view   \
     Touch: drag = aim, 2nd finger = action, tap position = swing (pick a scheme with G on the menu)";

/// The dialog's text on a touchscreen: the keyboard and pad bindings above
/// are noise to a phone player, who has neither.
const TOUCH_CONTROLS_TEXT: &str = "Drag to aim or run your fielder - a second finger pitches   \
     Buttons in the lower right: steal, bunt, pickoff, walk, dive, switch, throw, send, hold   \
     Batting: the Touch swing scheme you picked on the menu (tap, flick, hold or zone pad)   \
     II: pause / resume";

/// The dialog text for the device in use.
fn controls_text(device: ActiveDevice) -> &'static str {
    match device {
        ActiveDevice::Touch => TOUCH_CONTROLS_TEXT,
        ActiveDevice::Keyboard | ActiveDevice::Gamepad => CONTROLS_TEXT,
    }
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
    LineupHeader,
    Row(usize),
    BenchHeader,
    /// One bench player, tappable to pick them.
    BenchSlot(usize),
    /// The tappable swap row: puts the picked bench player in the picked
    /// slot (Enter / A on the keyboard and pad).
    Swap,
    /// The strike-zone overlay toggle's live state ("STRIKE ZONE: ON").
    ZoneToggle,
    /// The tappable quit row — without it a touch-only player could pause
    /// and resume but never leave a game (Q/East are unreachable by touch).
    Quit,
    Hint,
}

/// Marker for the quit row's `Interaction` query ([`tap_quit_row`]). Serves
/// the mouse too, for free. Blanked text collapses the row to zero size
/// while the board is hidden, so it can never be an invisible tap target.
#[derive(Component)]
struct SubsQuitButton;

/// The board's cursor state.
#[derive(Resource)]
struct SubsMenu {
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
                (update_board, update_controls_dialog, fit_board_layout).after(PauseInputSet),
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

/// Pauses only while the ball is truly dead; a refused press mid-play flashes
/// the banner so the Esc feels acknowledged rather than ignored.
#[allow(clippy::too_many_arguments)]
fn open_pause(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    play: Res<Play>,
    score: Res<ScoreBoard>,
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
        team: score.batting_team(),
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
        team: score.batting_team(),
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
    if regained && menu.auto_paused && !crate::game::transition_pending(&next_state) {
        menu.auto_paused = false;
        (*next_state).set_if_neq(GameState::Playing);
    }
}

/// Cursor moves and swaps while paused. The board repaints via change
/// detection on [`SubsMenu`] / [`Rosters`]; nothing is respawned.
fn board_controls(
    keyboard: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut tapped: ResMut<PauseTapped>,
    mut menu: ResMut<SubsMenu>,
    mut rosters: ResMut<Rosters>,
    mut settings: ResMut<Settings>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // A transition already decided this frame (the tappable quit row runs
    // first) must not be clobbered: without this, a same-frame pause press
    // turned a CONFIRMED quit back into a resume — the guard `open_pause`
    // carries for the same reason.
    if crate::game::transition_pending(&next_state) {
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
    // South swaps (Enter), North switches team (T) — Start resumes via
    // `pause_pressed` above. (Bindings are exercised headlessly only via
    // keyboard; the pad path needs a hardware pass.)
    let pad_pressed = |button: GamepadButton| pads.iter().any(|p| p.just_pressed(button));

    // Quit to menu: Q/East arms, a second press confirms, anything else
    // below cancels the armed state (TODO 65). The Paused → MainMenu
    // teardown lives in `game::GamePlugin`.
    if keyboard.just_pressed(KeyCode::KeyQ) || pad_pressed(GamepadButton::East) {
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
    // other setting (the settings screen itself only exists on the menu,
    // so the pause board is where mid-game preferences live).
    if keyboard.just_pressed(KeyCode::KeyZ) {
        settings.show_strike_zone = !settings.show_strike_zone;
    }

    let lineup_len = rosters.team(menu.team).lineup.len();
    let bench_len = rosters.team(menu.team).bench.len().max(1);
    if keyboard.just_pressed(KeyCode::ArrowUp) || pad_pressed(GamepadButton::DPadUp) {
        menu.slot = (menu.slot + lineup_len - 1) % lineup_len;
    }
    if keyboard.just_pressed(KeyCode::ArrowDown) || pad_pressed(GamepadButton::DPadDown) {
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
    if keyboard.just_pressed(KeyCode::Enter) || pad_pressed(GamepadButton::South) {
        let bench = menu.bench;
        let slot = rosters.team(menu.team).batting_index(menu.slot as u32 + 1);
        rosters.team_mut(menu.team).substitute(slot, bench);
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
    mut menu: ResMut<SubsMenu>,
    mut next_state: ResMut<NextState<GameState>>,
) {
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
    press_quit(&mut menu, &mut next_state);
}

/// The touch/mouse path through the rest of the board (the quit row has
/// its own, [`tap_quit_row`]): a starter's line picks the slot, a bench
/// player's line picks them, the swap row swaps, the lineup header switches
/// team, and the strike-zone line toggles it — what Up/Down, Left/Right,
/// Enter, T and Z do in [`board_controls`]. Touch rides raw hit-tests and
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
    mut settings: ResMut<Settings>,
    next_state: Res<NextState<GameState>>,
) {
    // O(1) early-out on the no-input frame, before any geometry work; and a
    // quit or resume already decided this frame owns it.
    if (interactions.is_empty() && !crate::game::input::pointer_pressed(&touches, &mouse))
        || crate::game::transition_pending(&next_state)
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
        match line.0 {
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
            SubsLineKind::ZoneToggle => settings.show_strike_zone = !settings.show_strike_zone,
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

/// Builds the board once at game start, hidden: every element painted with a
/// nonzero-alpha colour so the wasm extractor keeps it forever.
fn spawn_board(mut commands: Commands, theme: Res<Theme>) {
    let ui = &theme.ui;

    commands
        .spawn((SubsUi, KeepAliveUi, GameplayEntity, Visibility::Hidden, {
            // The board stacks its card above a controls dialog, so this
            // root is the one overlay that lays its children out in a
            // column rather than centring a single card.
            let (tier, mut node, bg) = overlay_root(z::PAUSE, OverlayPaint::Hidden, ui);
            node.flex_direction = FlexDirection::Column;
            node.row_gap = Val::Px(16.0);
            (tier, node, bg)
        }))
        .with_children(|screen| {
            screen
                .spawn((
                    SubsCard,
                    KeepAliveUi,
                    overlay_card(OverlayPaint::Hidden, Vec2::new(36.0, 24.0), 6.0, ui),
                ))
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
                        row_gap: Val::Px(4.0),
                        max_width: Val::Px(560.0),
                        ..default()
                    })
                    .with_children(|bench| {
                        for i in 0..BENCH_SLOTS {
                            bench.spawn((line_bundle(SubsLineKind::BenchSlot(i), 17.0), Button));
                        }
                    });
                    card.spawn(tappable(SubsLineKind::Swap, 16.0));
                    card.spawn(tappable(SubsLineKind::ZoneToggle, 14.0));
                    card.spawn((
                        line_bundle(SubsLineKind::Hint, 13.0),
                        TextLayout::new_with_justify(Justify::Center),
                    ));
                    // The one board row that must be reachable by touch: a
                    // Button (single-finger taps and the mouse both route
                    // through bevy_ui `Interaction` fine — the multi-touch
                    // first-finger caveat only bites held grips).
                    card.spawn((
                        line_bundle(SubsLineKind::Quit, 16.0),
                        SubsQuitButton,
                        Button,
                    ));
                });

            // Controls-help dialog: below the board, same painted-at-spawn /
            // shown-by-mutation idiom, own card so it reads as a distinct
            // panel rather than part of the substitution board.
            screen
                .spawn((
                    ControlsDialog,
                    KeepAliveUi,
                    Node {
                        // The reference width on a desktop, capped to the
                        // window on a phone so the lines wrap instead of
                        // running off both edges.
                        width: Val::Percent(94.0),
                        max_width: Val::Px(760.0),
                        padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(12.0)),
                        ..default()
                    },
                    BackgroundColor(hidden_tint(ui.panel_bg)),
                    BorderColor::all(hidden_tint(ui.panel_border)),
                ))
                .with_children(|card| {
                    card.spawn((
                        ControlsText,
                        Text::new(""),
                        TextFont {
                            // The only in-game controls reference — sized to
                            // be read, not squinted at (TODO 75).
                            font_size: 15.0,
                            ..default()
                        },
                        TextColor(ui.text_primary),
                        TextLayout::new_with_justify(Justify::Center),
                    ));
                });
        });
}

/// The window height (px) the board stacked over its controls dialog needs:
/// the board's 19 rows plus the six-line dialog and the gap between them.
const STACKED_BOARD_MIN_HEIGHT: f32 = 880.0;

/// Lays the board and the controls dialog side by side on a short
/// landscape screen (a phone held sideways): stacked, the two run taller
/// than the window and the dialog was squashed to one clipped line.
/// Guarded, so a steady window never dirties the root's layout.
fn fit_board_layout(
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut roots: Query<&mut Node, With<SubsUi>>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let size = window.size();
    // Below the height the UI was designed for, `ui::fit_ui_scale` is
    // already shrinking everything; side by side buys the rest back. The
    // stacked pair is taller than the design height, though: at 1024x768
    // (a small laptop window, an iPad) the dialog's last line ran off the
    // bottom of the screen (play test 2026-12-18), so stack only when the
    // window has the whole of it.
    let want = if size.x > size.y && size.y < STACKED_BOARD_MIN_HEIGHT {
        FlexDirection::Row
    } else {
        FlexDirection::Column
    };
    for mut node in &mut roots {
        if node.flex_direction != want {
            node.flex_direction = want;
            node.column_gap = Val::Px(16.0);
        }
    }
}

/// Paints the board while paused and blanks it (alpha kept nonzero) in every
/// other state — the show/hide-by-mutation pattern the HUD uses.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_board(
    state: Res<State<GameState>>,
    menu: Res<SubsMenu>,
    rosters: Res<Rosters>,
    settings: Res<Settings>,
    theme: Res<Theme>,
    device: Res<ActiveDevice>,
    added: Query<(), Added<SubsLine>>,
    mut roots: Query<(&mut BackgroundColor, &mut Visibility), (With<SubsUi>, Without<SubsCard>)>,
    mut cards: Query<(&mut BackgroundColor, &mut BorderColor), With<SubsCard>>,
    mut lines: Query<(&SubsLine, &mut Text, &mut TextColor)>,
) {
    let repaint = state.is_changed()
        || menu.is_changed()
        || rosters.is_changed()
        || settings.is_changed()
        || device.is_changed()
        || !added.is_empty();
    if !repaint {
        return;
    }
    let ui = &theme.ui;
    let visible = *state.get() == GameState::Paused;

    // Hidden by `Visibility` as well as by tint (TODO 97): the tinted card
    // and its controls dialog read as nested ghost outlines wherever the
    // hidden board overlapped a black sky. Spawned hidden, shown here.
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

    let roster = rosters.team(menu.team);
    for (line, mut text, mut color) in &mut lines {
        // One blanking path: hidden board, or a row with nothing to show.
        let Some((value, tint)) = visible
            .then(|| board_line(line.0, &menu, roster, &settings, *device, ui))
            .flatten()
        else {
            set_text_if_neq(&mut text, "");
            continue;
        };
        set_text_if_neq(&mut text, &value);
        color.0 = tint;
    }
}

/// The text and colour one board row shows, or `None` when the row should be
/// blank (past the end of a short lineup).
///
/// Pure: every input is a value the caller already has, so the whole board's
/// wording lives in one `match` a reader can check against the screen — and
/// the painter below keeps exactly one blanking path.
fn board_line(
    kind: SubsLineKind,
    menu: &SubsMenu,
    roster: &TeamRoster,
    settings: &Settings,
    device: ActiveDevice,
    ui: &UiTheme,
) -> Option<(String, Color)> {
    let touch = device == ActiveDevice::Touch;
    let (value, tint) = match kind {
        SubsLineKind::Title => ("PAUSED".to_string(), ui.accent),
        SubsLineKind::LineupHeader => (
            if touch {
                format!(
                    "SUBSTITUTIONS - {} LINEUP  (tap for {})",
                    menu.team.label(),
                    menu.team.other().label()
                )
            } else {
                format!("SUBSTITUTIONS - {} LINEUP", menu.team.label())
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
        SubsLineKind::ZoneToggle => (
            format!(
                "STRIKE ZONE: {}",
                if settings.show_strike_zone {
                    "ON"
                } else {
                    "OFF"
                }
            ),
            if settings.show_strike_zone {
                ui.text_primary
            } else {
                ui.text_dim
            },
        ),
        SubsLineKind::Quit => {
            if menu.quit_armed {
                ("[ TAP QUIT AGAIN TO CONFIRM ]".to_string(), ui.tone_bad)
            } else {
                ("[ QUIT TO MENU ]".to_string(), ui.text_dim)
            }
        }
        SubsLineKind::Hint => {
            if menu.quit_armed {
                (
                    // Device-complete: the row is tappable now, and a
                    // touch-only player has no "other key" — any other
                    // tap cancels the same way.
                    "QUIT TO MENU? Q/B or quit tap again confirms - anything else cancels"
                        .to_string(),
                    ui.tone_bad,
                )
            } else if touch {
                (
                    "Tap a starter, then a bench player, then SWAP   II resumes".to_string(),
                    ui.text_dim,
                )
            } else {
                (
                "Up/Down slot   Left/Right bench   Enter/A swap   T/Y team   Z zone   Q quit   Esc/P/Start resume"
                    .to_string(),
                ui.text_dim,
            )
            }
        }
    };
    Some((value, tint))
}

/// Paints the controls-help dialog while paused and blanks it (alpha kept
/// nonzero) otherwise — the same show/hide-by-mutation pattern as the board.
fn update_controls_dialog(
    state: Res<State<GameState>>,
    theme: Res<Theme>,
    device: Res<ActiveDevice>,
    mut cards: Query<(&mut BackgroundColor, &mut BorderColor), With<ControlsDialog>>,
    mut text: Query<&mut Text, With<ControlsText>>,
) {
    if !(state.is_changed() || device.is_changed()) {
        return;
    }
    let ui = &theme.ui;
    let visible = *state.get() == GameState::Paused;

    for (mut bg, mut border) in &mut cards {
        if visible {
            bg.0 = ui.panel_bg;
            *border = BorderColor::all(ui.panel_border);
        } else {
            bg.0 = hidden_tint(ui.panel_bg);
            *border = BorderColor::all(hidden_tint(ui.panel_border));
        }
    }
    for mut text in &mut text {
        **text = if visible {
            controls_text(*device).to_string()
        } else {
            String::new()
        };
    }
}
