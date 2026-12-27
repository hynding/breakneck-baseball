//! Input abstraction.
//!
//! Every gameplay system reads intent from a single normalized [`Intents`]
//! resource instead of touching keyboards or gamepads directly. Each team's
//! [`TeamIntent`] is refreshed every frame from whatever [`InputSource`] is
//! assigned to that team (a game controller, a keyboard scheme, or the CPU).
//!
//! This is what lets pitching/batting code run identically for a human and the
//! AI: the CPU systems (see `game::flow`/`game::player`) simply write into the same
//! [`TeamIntent`] the human input would have produced.

use bevy::input::gamepad::GamepadConnectionEvent;
use bevy::prelude::*;

use crate::game::Team;

// ── Per-team intent ───────────────────────────────────────────────────────────

/// Normalized input for one team for the current frame.
///
/// Meaning depends on whether the team is on offense or defense:
/// - **Defense (pitching):** `aim` steers where the pitch crosses the plate,
///   `action` releases the pitch.
/// - **Offense (batting):** `aim` steers the swing direction (pull/center/oppo),
///   `action` swings.
///
/// `secondary` is the running-game button on both sides: the defense's
/// pickoff throw, the offense's steal call.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct TeamIntent {
    /// Directional aim, components in −1.0..=1.0.
    pub aim: Vec2,
    /// Primary button was pressed this frame (pitch release / swing).
    pub action: bool,
    /// Primary button is currently held (the Swing Meter's load state —
    /// `action` is the edge, this is the level).
    pub action_held: bool,
    /// Secondary button was pressed this frame — the running game: a
    /// pickoff throw on defense, a steal call on offense (E / Right-Shift /
    /// pad East).
    pub secondary: bool,
    /// The manager's call was pressed this frame: squaring around to bunt
    /// on offense (pressed again, pulling back), an intentional walk on
    /// defense (Q / Slash / pad North).
    pub tactic: bool,
    /// Absolute zone-plane cursor (world x / height, meters), for devices
    /// that aim by position rather than velocity — today the Zone Pad touch
    /// scheme. `None` for sticks/keys; the PCI adapter snaps to it when set.
    pub cursor: Option<Vec2>,
    /// The aim came from keys: all-or-nothing, never a partial deflection.
    /// Consumers that treat full deflection as an extreme (a pitch thrown
    /// off the plate) read this to give keys the measured version instead.
    pub digital_aim: bool,
}

impl TeamIntent {
    /// Folds a preferred device's contribution over this one: its aim wins
    /// when nonzero (a deflected stick or a deliberate finger beats resting
    /// keys), edges and holds OR together, and its cursor wins when set.
    /// The one merge policy — used for pad-over-keyboard and touch-over-
    /// keyboard alike, so the two layerings can never drift.
    pub fn overlay(&mut self, preferred: &TeamIntent) {
        if preferred.aim != Vec2::ZERO {
            self.aim = preferred.aim;
            self.digital_aim = preferred.digital_aim;
        }
        self.action |= preferred.action;
        self.action_held |= preferred.action_held;
        self.secondary |= preferred.secondary;
        self.tactic |= preferred.tactic;
        self.cursor = preferred.cursor.or(self.cursor);
    }
}

/// Whether the screen is looking back at home plate this frame (the
/// behind-the-pitcher duel view), so a human's left/right must be
/// mirrored to stay screen-relative. Every aim channel maps screen-right
/// to world −x (`rules::aim_to_world_x`), which is screen-right only from
/// the plate side; from the pitcher's side it is screen-left. Written by
/// `game::camera` (a presentation fact); read by [`gather_intents`], which
/// flips only *device* input — the CPU and the Director's scripts write
/// world-convention aims and are never touched.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AimMirror(pub bool);

impl AimMirror {
    /// `intent` as the world-convention aim the gameplay systems read.
    pub fn apply(self, mut intent: TeamIntent) -> TeamIntent {
        if self.0 {
            intent.aim.x = -intent.aim.x;
            if let Some(c) = intent.cursor.as_mut() {
                c.x = -c.x;
            }
        }
        intent
    }
}

/// This frame's normalized touch contribution — a [`TeamIntent`] (the same
/// channels every device produces; a new channel added there reaches touch
/// automatically), written by `touch::read_touch` and merged into the
/// touch-owned slot by [`gather_intents`] via [`TeamIntent::overlay`]. Owned
/// here (the seam that consumes it) so the input plugin stands alone; the
/// touch module re-exports it. Neutral when no window exists, no slot is
/// touch-owned, or the game isn't in `Playing` — but NOT under
/// `TouchScheme::Off`, whose generic mapping (drag = aim, tap = action)
/// stays live so a scheme-less touch device is always playable.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub struct TouchIntent(pub TeamIntent);

/// Normalized intent for both teams, rebuilt every frame.
#[derive(Resource, Default, Debug)]
pub struct Intents {
    pub home: TeamIntent,
    pub away: TeamIntent,
}

impl Intents {
    /// Intent for the given team.
    pub fn get(&self, team: Team) -> TeamIntent {
        match team {
            Team::Home => self.home,
            Team::Away => self.away,
        }
    }

    /// Mutable intent for the given team (used by CPU systems to inject input).
    pub fn get_mut(&mut self, team: Team) -> &mut TeamIntent {
        match team {
            Team::Home => &mut self.home,
            Team::Away => &mut self.away,
        }
    }
}

// ── Input sources ─────────────────────────────────────────────────────────────

/// Two keyboard layouts so two people can share one keyboard when controllers
/// are unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyScheme {
    /// WASD + Space (E: pickoff / steal).
    Primary,
    /// Arrow keys + Right-Control (Right-Shift: pickoff / steal).
    Secondary,
}

impl KeyScheme {
    /// The team's half of a shared keyboard: Home = Primary (WASD + Space),
    /// Away = Secondary (arrows + Right-Ctrl). The ONE team→scheme mapping
    /// — the pad-owned slot's keyboard fill, hotplug re-assignment, the
    /// Director's pseudo-human routing, and `assign_controllers` all
    /// consult it, so a future swap-sides option can't give a slot the
    /// other player's keys at one forgotten copy.
    pub fn for_team(team: Team) -> Self {
        match team {
            Team::Home => KeyScheme::Primary,
            Team::Away => KeyScheme::Secondary,
        }
    }

    /// The scheme's running-game key (pickoff on defense, steal on offense):
    /// E sits beside WASD, Right-Shift above the arrows' Right-Ctrl.
    pub fn secondary_key(self) -> KeyCode {
        match self {
            KeyScheme::Primary => KeyCode::KeyE,
            KeyScheme::Secondary => KeyCode::ShiftRight,
        }
    }

    /// The scheme's manager's-call key (bunt on offense, intentional walk
    /// on defense): Q beside WASD, Slash beside the arrows' Right-Shift.
    pub fn tactic_key(self) -> KeyCode {
        match self {
            KeyScheme::Primary => KeyCode::KeyQ,
            KeyScheme::Secondary => KeyCode::Slash,
        }
    }

    /// The running-game key as the HUD names it.
    pub fn secondary_label(self) -> &'static str {
        match self {
            KeyScheme::Primary => "E",
            KeyScheme::Secondary => "R-SHIFT",
        }
    }
}

/// Where a team's input comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputSource {
    /// A connected game controller (the gamepad entity).
    Gamepad(Entity),
    /// A keyboard layout.
    Keyboard(KeyScheme),
    /// Driven by the AI. Intent is written by CPU systems, not this module.
    Cpu,
}

/// Which input source drives each team. Chosen at game start from the selected
/// mode and the set of connected controllers, and updated on hotplug.
#[derive(Resource, Debug)]
pub struct Controllers {
    pub home: InputSource,
    pub away: InputSource,
    /// Which team the touchscreen currently drives — resolved each frame by
    /// `touch::resolve_touch_owner` from the slot layout *and* whether a
    /// Director owns the slot at runtime (a directed pseudo-human slot is
    /// never touch-owned: its configured batting style must hold, in every
    /// build). `None` when no slot is touch-driven. Living on the device
    /// model means `style_for`, `gather_intents`, and the overlay all read
    /// ownership from the struct they already hold — nothing threads it.
    pub touch_team: Option<Team>,
}

impl Default for Controllers {
    fn default() -> Self {
        // Sensible default before a mode is chosen: single keyboard vs CPU.
        Self {
            home: InputSource::Keyboard(KeyScheme::for_team(Team::Home)),
            away: InputSource::Cpu,
            touch_team: None,
        }
    }
}

impl Controllers {
    pub fn source(&self, team: Team) -> InputSource {
        match team {
            Team::Home => self.home,
            Team::Away => self.away,
        }
    }

    /// Which settings slot (P1 = 0, P2 = 1) drives this team, or `None` for
    /// the CPU. Home is always P1's team when human; Away is P2's (or the
    /// solo player's opponent).
    pub fn player_index(&self, team: Team) -> Option<usize> {
        match (team, self.source(team)) {
            (_, InputSource::Cpu) => None,
            (Team::Home, _) => Some(0),
            (Team::Away, _) => Some(1),
        }
    }

    /// What the HUD calls this team's running-game button (pickoff / steal),
    /// or `None` for the CPU. A pad-owned slot names the pad's East face
    /// button (the keyboard stays live underneath); "" for a touch
    /// player, whose thumb button already says what it does.
    pub fn secondary_label(&self, team: Team) -> Option<&'static str> {
        if self.touch_team == Some(team) {
            return Some("");
        }
        match self.source(team) {
            InputSource::Cpu => None,
            InputSource::Keyboard(scheme) => Some(scheme.secondary_label()),
            InputSource::Gamepad(_) => Some("B"),
        }
    }
}

// ── Plugin ────────────────────────────────────────────────────────────────────

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Intents>()
            .init_resource::<Controllers>()
            // Owned and initialized here (the seam that consumes it); the
            // touch module is its writer.
            .init_resource::<TouchIntent>()
            .init_resource::<ActiveDevice>()
            .init_resource::<AimMirror>()
            // Rebuild intents early each frame so all gameplay systems see them.
            .add_systems(PreUpdate, gather_intents)
            // In `Update`, not `PreUpdate`: synthetic presses (the Director's
            // `DriveGame` seam, which tests and autoplay use) land after
            // `PreUpdate`, and must count as use too. Before the menu, so a
            // press flips the hints the same frame the menu reads it.
            .add_systems(
                Update,
                track_active_device.before(crate::game::menu::MenuUpdateSet),
            )
            // Hotplug rewrites `Controllers`, which the AI and fielding read
            // — pinned first in the gameplay pipeline so the trajectory never
            // depends on an ambiguity tie-break (see `GameplayOrder`).
            .add_systems(
                Update,
                handle_gamepad_hotplug.in_set(crate::game::GameplayOrder::Input),
            );
    }
}

// ── Systems ───────────────────────────────────────────────────────────────────

/// Rebuilds [`Intents`] for both human-driven teams. CPU teams are left at their
/// current value so CPU systems (which run later) can populate them.
///
/// The touchscreen ([`TouchIntent`], produced just before this system)
/// rides the touch-owned slot (`Controllers::touch_team`, resolved by
/// `touch::resolve_touch_owner`) the way the keyboard rides a pad-owned
/// slot: merged in, winning the aim only when it says something.
pub(crate) fn gather_intents(
    controllers: Res<Controllers>,
    keyboard: Res<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    touch: Res<TouchIntent>,
    mirror: Res<AimMirror>,
    mut intents: ResMut<Intents>,
) {
    let touch_team = controllers.touch_team;
    for team in [Team::Home, Team::Away] {
        let (mut intent, pad_intent) = match controllers.source(team) {
            // CPU intents are written by AI systems; don't clobber them here.
            InputSource::Cpu => continue,
            InputSource::Keyboard(scheme) => (keyboard_intent(&keyboard, scheme), None),
            InputSource::Gamepad(entity) => {
                // The keyboard always stays live under a pad-owned slot
                // (TODO 72 — a plugged-in-but-idle controller used to make
                // the advertised keys completely dead, and a vanished pad
                // must not either): keyboard base, pad layered when present.
                let scheme = KeyScheme::for_team(team);
                (
                    keyboard_intent(&keyboard, scheme),
                    gamepads.get(entity).ok().map(gamepad_intent),
                )
            }
        };
        // One overlay sequence for every human source: touch rides the
        // touch-owned slot, then the pad (when speaking) wins over both.
        if touch_team == Some(team) {
            intent.overlay(&touch.0);
        }
        if let Some(pad_intent) = pad_intent {
            intent.overlay(&pad_intent);
        }
        *intents.get_mut(team) = mirror.apply(intent);
    }
}

/// Whether any of this frame's touchdowns landed inside a laid-out UI
/// node's rect ([`node_screen_rect`]) — the raw sibling of the
/// `Interaction` path, for targets that must accept instantaneous taps
/// (down+up in one frame batch never becomes `Pressed`) and second-finger
/// taps (bevy_ui attributes multi-touch presses to the FIRST held finger).
pub(crate) fn touched_rect(touches: &Touches, rect: Rect) -> bool {
    touched_rect_ids(touches, rect).next().is_some()
}

/// The containment scan's rect-space core — ONE body, so a DPI or upgrade
/// fix to `Touch::position` handling reaches every hit-test site: the
/// node-based surfaces AND the translator's hand-computed chrome rect
/// (`touch::claim_pause_region_taps`), whose drawn and claimed regions
/// must never disagree with the node surfaces'.
pub(crate) fn touched_rect_ids(touches: &Touches, rect: Rect) -> impl Iterator<Item = u64> + '_ {
    touches
        .iter_just_pressed()
        .filter(move |t| rect.contains(t.position()))
        .map(|t| t.id())
}

/// A laid-out UI node's on-screen rect in LOGICAL window pixels (the space
/// touch positions and the window cursor report in) — the one encoding of
/// the physical-layout conversion, shared by the touch and mouse hit-tests.
///
/// Takes the node's [`UiGlobalTransform`], never `GlobalTransform`: since
/// Bevy 0.17 UI nodes carry only the former, so a `GlobalTransform` query
/// over Buttons silently matches nothing — every tap and click surface was
/// dead on the web until this changed (guard: `tests/e2e/menu_tap.rs`).
/// And it needs the [`UiScale`]: a node's `inverse_scale_factor` undoes the
/// window's DPI *times* the UI scale, which lands in UI units — off from
/// window pixels whenever `ui::fit_ui_scale` shrinks the UI for a phone.
pub(crate) fn node_screen_rect(
    node: &ComputedNode,
    transform: &UiGlobalTransform,
    ui_scale: &UiScale,
) -> Rect {
    let scale = node.inverse_scale_factor() * ui_scale.0;
    Rect::from_center_size(transform.translation * scale, node.size() * scale)
}

/// Whether EITHER pointing device pressed inside a laid-out node's rect
/// this frame: a raw touchdown ([`touched_rect`]) or a mouse click at the
/// window cursor — the one home for the mouse half of the containment
/// math, beside its touch sibling (the game-over card consumes it).
pub(crate) fn pointer_on_rect(
    touches: &Touches,
    mouse: &ButtonInput<MouseButton>,
    window: Option<&Window>,
    rect: Rect,
) -> bool {
    touched_rect(touches, rect)
        || (mouse.just_pressed(MouseButton::Left)
            && window
                .and_then(Window::cursor_position)
                .is_some_and(|p| rect.contains(p)))
}

/// One Button's activation this frame: the bevy_ui `Interaction` edge for
/// the MOUSE ([`mouse_pressed_on`]), or a raw touchdown inside its
/// [`node_screen_rect`] for TOUCH — one bool, so a press tripping both
/// halves still activates once.
pub(crate) fn button_pressed(
    interactions: &Query<&Interaction, (Changed<Interaction>, With<Button>)>,
    entity: Entity,
    touches: &Touches,
    mouse: &ButtonInput<MouseButton>,
    rect: Rect,
) -> bool {
    mouse_pressed_on(mouse, interactions.get(entity).ok().into_iter())
        || touched_rect(touches, rect)
}

/// The MOUSE half of a Button activation: a real mouse press this frame
/// AND a `Pressed` edge among the given `Interaction` changes. The mouse
/// gate is the multi-touch attribution policy, and this is its ONE body:
/// bevy_ui attributes a press edge to whichever pointer position it
/// sampled, so with one finger resting on surface A and a second finger
/// tapping surface B, the `Pressed` edge can land on A — ungated, one
/// physical tap activated two rows (or read a resume tap as a quit).
/// Touch activation therefore never rides `Interaction`: every touch
/// surface pairs this with its own raw hit-test, which cannot
/// misattribute (and an instantaneous tap never becomes `Pressed` anyway).
pub(crate) fn mouse_pressed_on<'a>(
    mouse: &ButtonInput<MouseButton>,
    mut interactions: impl Iterator<Item = &'a Interaction>,
) -> bool {
    mouse.just_pressed(MouseButton::Left) && interactions.any(|i| *i == Interaction::Pressed)
}

/// "Any pointing device pressed this frame" — the pair every screen-serving
/// `Button` must treat together (touch and mouse ride the same
/// `Interaction` path). An armed-quit cancel bug came from enumerating one
/// and not the other; pointer pre-checks call this, and pointer-on-a-node
/// tests call [`pointer_on_node`].
pub(crate) fn pointer_pressed(touches: &Touches, mouse: &ButtonInput<MouseButton>) -> bool {
    touches.any_just_pressed() || mouse.just_pressed(MouseButton::Left)
}

fn gamepad_intent(pad: &Gamepad) -> TeamIntent {
    // Prefer the analog stick; fall back to the d-pad for aim. Below the
    // dead-zone the stick reads as exactly zero — without it, resting-stick
    // drift integrated into the PCI cursor all at-bat (TODO 73).
    let mut aim = pad.left_stick();
    if aim.length() < 0.2 {
        let dpad = pad.dpad();
        aim = if dpad.length() > 0.0 {
            dpad
        } else {
            Vec2::ZERO
        };
    }
    TeamIntent {
        aim,
        action: pad.just_pressed(GamepadButton::South),
        action_held: pad.pressed(GamepadButton::South),
        secondary: pad.just_pressed(GamepadButton::East),
        tactic: pad.just_pressed(GamepadButton::North),
        // Struct-update: channels a physical device can never produce (the
        // absolute cursor) stay at their defaults without a per-channel
        // edit at every constructor.
        ..default()
    }
}

fn keyboard_intent(keyboard: &ButtonInput<KeyCode>, scheme: KeyScheme) -> TeamIntent {
    let (up, down, left, right, action) = match scheme {
        KeyScheme::Primary => (
            KeyCode::KeyW,
            KeyCode::KeyS,
            KeyCode::KeyA,
            KeyCode::KeyD,
            KeyCode::Space,
        ),
        KeyScheme::Secondary => (
            KeyCode::ArrowUp,
            KeyCode::ArrowDown,
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::ControlRight,
        ),
    };
    let secondary = scheme.secondary_key();
    // MacBook keyboards have no Right Ctrl: Right Option/Alt is player
    // two's action too.
    let alt_action = match scheme {
        KeyScheme::Primary => None,
        KeyScheme::Secondary => Some(KeyCode::AltRight),
    };
    let action_pressed =
        keyboard.just_pressed(action) || alt_action.is_some_and(|k| keyboard.just_pressed(k));
    let action_down = keyboard.pressed(action) || alt_action.is_some_and(|k| keyboard.pressed(k));

    let mut aim = Vec2::ZERO;
    if keyboard.pressed(up) {
        aim.y += 1.0;
    }
    if keyboard.pressed(down) {
        aim.y -= 1.0;
    }
    if keyboard.pressed(left) {
        aim.x -= 1.0;
    }
    if keyboard.pressed(right) {
        aim.x += 1.0;
    }

    TeamIntent {
        // Clamped to the stick's unit circle: raw per-axis sums gave a
        // diagonal |aim| of 1.41 — a wider pitch envelope and a ~41% faster
        // diagonal PCI cursor than any pad player could reach (TODO 73).
        aim: aim.clamp_length_max(1.0),
        digital_aim: aim != Vec2::ZERO,
        action: action_pressed,
        action_held: action_down,
        secondary: keyboard.just_pressed(secondary),
        tactic: keyboard.just_pressed(scheme.tactic_key()),
        ..default()
    }
}

/// Keeps [`Controllers`] valid across gamepad hotplug, both directions
/// (TODO 72): a disconnected pad falls back to keyboard so the game keeps
/// running, and a (re)connected pad reclaims the first human slot that is
/// stuck on keyboard — with a banner on each edge so the player knows what
/// their team is listening to. CPU slots are never touched.
fn handle_gamepad_hotplug(
    mut events: MessageReader<GamepadConnectionEvent>,
    mut controllers: ResMut<Controllers>,
    mut banner: MessageWriter<crate::game::flow::PlayBanner>,
) {
    for event in events.read() {
        if event.disconnected() {
            for (team, label) in [(Team::Home, "P1"), (Team::Away, "P2")] {
                let scheme = KeyScheme::for_team(team);
                if controllers.source(team) == InputSource::Gamepad(event.gamepad) {
                    let slot = match team {
                        Team::Home => &mut controllers.home,
                        Team::Away => &mut controllers.away,
                    };
                    *slot = InputSource::Keyboard(scheme);
                    banner.write(crate::game::flow::PlayBanner::new(
                        format!("PAD LOST - {label} ON KEYBOARD"),
                        crate::game::flow::BannerTone::Info,
                    ));
                }
            }
        } else if event.connected() {
            for (team, label) in [(Team::Home, "P1"), (Team::Away, "P2")] {
                if matches!(controllers.source(team), InputSource::Keyboard(_)) {
                    let slot = match team {
                        Team::Home => &mut controllers.home,
                        Team::Away => &mut controllers.away,
                    };
                    *slot = InputSource::Gamepad(event.gamepad);
                    banner.write(crate::game::flow::PlayBanner::new(
                        format!("PAD CONNECTED - {label}"),
                        crate::game::flow::BannerTone::Info,
                    ));
                    break;
                }
            }
        }
    }
}

// ── Active device & menu navigation ───────────────────────────────────────────

/// The device the player last pressed something on — what the menus'
/// on-screen instructions describe, so a pad player isn't reading keyboard
/// hotkeys (and a phone player neither). Display only: it never decides who
/// controls a team ([`Controllers`] does).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDevice {
    Keyboard,
    Gamepad,
    Touch,
}

impl Default for ActiveDevice {
    fn default() -> Self {
        if primary_pointer_is_coarse() {
            ActiveDevice::Touch
        } else {
            ActiveDevice::Keyboard
        }
    }
}

/// Whether the browser reports a finger as its primary pointer — the
/// pre-first-touch guess, so a phone's first menu already shows tap hints
/// (a touchscreen laptop's primary pointer stays `fine`).
#[cfg(target_arch = "wasm32")]
fn primary_pointer_is_coarse() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(pointer: coarse)").ok().flatten())
        .is_some_and(|q| q.matches())
}

#[cfg(not(target_arch = "wasm32"))]
fn primary_pointer_is_coarse() -> bool {
    false
}

/// Follows the last-used device. A newly connected pad counts as use, so a
/// console boot with a pad but no press yet shows pad hints. The mouse
/// never counts: browsers synthesize mouse clicks from taps, which would
/// flip a phone back to keyboard hints after every touch. The left stick
/// doesn't either — a resting stick's drift, or one held while typing,
/// would flicker the hints; its presses still count through the buttons.
fn track_active_device(
    keyboard: Res<ButtonInput<KeyCode>>,
    touches: Res<Touches>,
    pads: Query<&Gamepad>,
    added_pads: Query<(), Added<Gamepad>>,
    mut device: ResMut<ActiveDevice>,
) {
    let used = if touches.any_just_pressed() {
        ActiveDevice::Touch
    } else if keyboard.get_just_pressed().next().is_some() {
        ActiveDevice::Keyboard
    } else if !added_pads.is_empty() || pads.iter().any(|p| p.get_just_pressed().next().is_some()) {
        ActiveDevice::Gamepad
    } else {
        return;
    };
    device.set_if_neq(used);
}

/// One frame of cursor-menu input: the conventional roles shared by every
/// cursor screen (the main menu, the settings screen). Keyboard arrows and
/// Enter ride along so keyboard players get the same cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MenuNav {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    /// Gamepad **South** (A) or Enter — activate the focused row.
    pub confirm: bool,
}

impl MenuNav {
    pub fn any(self) -> bool {
        self != MenuNav::default()
    }
}

/// Left-stick deflection that counts as a menu step, and the slack it must
/// fall back under before the next one (hysteresis, so a stick resting
/// near the threshold can't chatter).
const STICK_ENGAGE: f32 = 0.6;
const STICK_RELEASE: f32 = 0.3;

/// Per-pad left-stick latch: a stick push is one step, not one per frame.
/// Held as a system `Local` by each cursor screen.
#[derive(Default)]
pub(crate) struct StickLatch(Vec<(Entity, IVec2)>);

/// The latched stick direction after this frame's reading: a dominant axis
/// past [`STICK_ENGAGE`] latches its sign, a stick back inside
/// [`STICK_RELEASE`] unlatches, and anything between holds the latch.
pub(crate) fn stick_step(latched: IVec2, stick: Vec2) -> IVec2 {
    let (ax, ay) = (stick.x.abs(), stick.y.abs());
    if ax.max(ay) >= STICK_ENGAGE {
        if ax >= ay {
            IVec2::new(stick.x.signum() as i32, 0)
        } else {
            IVec2::new(0, stick.y.signum() as i32)
        }
    } else if ax.max(ay) < STICK_RELEASE {
        IVec2::ZERO
    } else {
        latched
    }
}

/// Reads this frame's [`MenuNav`] from the keyboard and every pad's D-pad,
/// left stick and A button.
pub(crate) fn menu_nav(
    keyboard: &ButtonInput<KeyCode>,
    pads: &Query<(Entity, &Gamepad)>,
    latch: &mut StickLatch,
) -> MenuNav {
    let pad = |b: GamepadButton| pads.iter().any(|(_, p)| p.just_pressed(b));
    let mut nav = MenuNav {
        up: keyboard.just_pressed(KeyCode::ArrowUp) || pad(GamepadButton::DPadUp),
        down: keyboard.just_pressed(KeyCode::ArrowDown) || pad(GamepadButton::DPadDown),
        left: keyboard.just_pressed(KeyCode::ArrowLeft) || pad(GamepadButton::DPadLeft),
        right: keyboard.just_pressed(KeyCode::ArrowRight) || pad(GamepadButton::DPadRight),
        confirm: keyboard.just_pressed(KeyCode::Enter)
            || keyboard.just_pressed(KeyCode::NumpadEnter)
            || pad(GamepadButton::South),
    };
    // Unplugged pads drop out of the latch.
    latch.0.retain(|(e, _)| pads.contains(*e));
    for (entity, gamepad) in pads {
        let slot = match latch.0.iter().position(|(e, _)| *e == entity) {
            Some(i) => i,
            None => {
                latch.0.push((entity, IVec2::ZERO));
                latch.0.len() - 1
            }
        };
        let before = latch.0[slot].1;
        let after = stick_step(before, gamepad.left_stick());
        latch.0[slot].1 = after;
        if after != before {
            match (after.x, after.y) {
                (0, 1) => nav.up = true,
                (0, -1) => nav.down = true,
                (-1, 0) => nav.left = true,
                (1, 0) => nav.right = true,
                _ => {}
            }
        }
    }
    nav
}

/// Assigns input sources to teams given the chosen mode and the currently
/// connected controllers. Used by the menu when a game starts.
pub fn assign_controllers(mode: crate::game::GameMode, pads: &[Entity]) -> Controllers {
    use crate::game::GameMode;
    match mode {
        GameMode::OnePlayer => Controllers {
            home: pads
                .first()
                .copied()
                .map(InputSource::Gamepad)
                .unwrap_or(InputSource::Keyboard(KeyScheme::for_team(Team::Home))),
            away: InputSource::Cpu,
            touch_team: None,
        },
        GameMode::TwoPlayers => Controllers {
            home: pads
                .first()
                .copied()
                .map(InputSource::Gamepad)
                .unwrap_or(InputSource::Keyboard(KeyScheme::for_team(Team::Home))),
            away: pads
                .get(1)
                .copied()
                .map(InputSource::Gamepad)
                .unwrap_or(InputSource::Keyboard(KeyScheme::for_team(Team::Away))),
            touch_team: None,
        },
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "input.test.rs"]
mod tests;
