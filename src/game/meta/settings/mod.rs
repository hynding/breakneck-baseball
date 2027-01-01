//! Player-facing options: the persistent [`Settings`] resource, its storage
//! seam, and the settings screen (`screen.rs`). Batting styles are stored
//! here and consumed by the batting input adapters (spec §3); until those
//! land the values are inert data.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use bevy::log::warn;

use crate::game::GameState;
use crate::game::season::{self, Season};

mod screen;
pub use screen::{SettingsCursorRow, open_settings};

/// Which batting input front-end a player uses (spec §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BattingStyle {
    ClassicTiming,
    SwingMeter,
    PciCursor,
}

impl BattingStyle {
    /// Settings-row value text. PCI carries its input recommendation.
    pub fn label(self) -> &'static str {
        match self {
            BattingStyle::ClassicTiming => "Classic timing",
            BattingStyle::SwingMeter => "Swing meter",
            BattingStyle::PciCursor => "PCI cursor (gamepad recommended)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            BattingStyle::ClassicTiming => BattingStyle::SwingMeter,
            BattingStyle::SwingMeter => BattingStyle::PciCursor,
            BattingStyle::PciCursor => BattingStyle::ClassicTiming,
        }
    }

    pub fn prev(self) -> Self {
        self.next().next()
    }
}

/// Which touch swing mechanic drives P1's batting when a touchscreen is in
/// play. Each scheme is a different precision mechanic; the grading spine is
/// untouched because every scheme routes through an existing [`BattingStyle`]
/// adapter (see [`TouchScheme::batting_style`]). `Off` (the default) keeps
/// the *generic* touch mapping live (drag = aim, tap/second finger = the
/// action button — so a touch-only device is always playable) but adds no
/// swing mechanic and never overrides P1's configured batting style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TouchScheme {
    /// No swing scheme: generic touch only (drag = aim, tap = action);
    /// P1's configured batting style applies.
    #[default]
    Off,
    /// Tap anywhere = swing at that instant; tap position vs. screen center
    /// aims the swing. Grades via Classic timing.
    Tap,
    /// Rest a thumb, then flick upward through the ball; the flick moment is
    /// the swing instant, its direction the aim. Grades via Classic timing.
    Flick,
    /// Hold to load, drag to aim, release to swing. Grades via the Swing
    /// Meter (the load bar UI applies).
    HoldRelease,
    /// A left-side pad maps the finger absolutely onto the strike zone (the
    /// PCI cursor snaps to it); the right-side button swings. Grades via PCI.
    ZonePad,
}

impl TouchScheme {
    /// Settings-row / menu-line value text.
    pub fn label(self) -> &'static str {
        match self {
            TouchScheme::Off => "Off (basic taps)",
            TouchScheme::Tap => "Tap (timing)",
            TouchScheme::Flick => "Flick (gesture timing)",
            TouchScheme::HoldRelease => "Hold + release (meter)",
            TouchScheme::ZonePad => "Zone pad (aim + button)",
        }
    }

    /// Which batting adapter grades this scheme's swings, or `None` when the
    /// scheme is off (P1's configured [`BattingStyle`] applies unchanged).
    pub fn batting_style(self) -> Option<BattingStyle> {
        match self {
            TouchScheme::Off => None,
            TouchScheme::Tap | TouchScheme::Flick => Some(BattingStyle::ClassicTiming),
            TouchScheme::HoldRelease => Some(BattingStyle::SwingMeter),
            TouchScheme::ZonePad => Some(BattingStyle::PciCursor),
        }
    }

    pub fn next(self) -> Self {
        match self {
            TouchScheme::Off => TouchScheme::Tap,
            TouchScheme::Tap => TouchScheme::Flick,
            TouchScheme::Flick => TouchScheme::HoldRelease,
            TouchScheme::HoldRelease => TouchScheme::ZonePad,
            TouchScheme::ZonePad => TouchScheme::Off,
        }
    }

    pub fn prev(self) -> Self {
        // 4 nexts = 1 prev in a 5-cycle.
        self.next().next().next().next()
    }
}

/// Which plays get an instant replay (`game::replay`). A play that ends the
/// half-inning never does: the rigs are already dressed for the next half,
/// and a replay carries only poses. Cycled from the settings screen's
/// REPLAYS row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReplayMode {
    /// Never.
    Off,
    /// A home run, a walk-off on a ball in play, a throw home or a dive.
    #[default]
    BigPlays,
    /// Every ball hit (fouls that went into play included).
    Always,
}

impl ReplayMode {
    pub fn label(self) -> &'static str {
        match self {
            ReplayMode::Off => "Off",
            ReplayMode::BigPlays => "Big plays",
            ReplayMode::Always => "Always",
        }
    }

    pub fn next(self) -> Self {
        match self {
            ReplayMode::Off => ReplayMode::BigPlays,
            ReplayMode::BigPlays => ReplayMode::Always,
            ReplayMode::Always => ReplayMode::Off,
        }
    }

    pub fn prev(self) -> Self {
        self.next().next()
    }
}

/// How much of the fielding a human defense does by hand (settings
/// FIELDING row; one level for every human player). The CPU always plays
/// the automatic defense, so this never moves the balance economy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FieldingControl {
    /// The defense plays itself: the stick never steers a fielder and the
    /// holder always makes the smart throw.
    Auto,
    /// The long-standing default: the automatic chase and throw run, and
    /// the stick takes over the fielder playing the ball while it is
    /// deflected; aiming a base and pressing action picks the throw.
    #[default]
    Assisted,
    /// The fielder playing the ball moves only when the stick moves him
    /// (no automatic route, no hand-off to a team mate), and the switch
    /// button hands the ball to the fielder closest to it.
    Manual,
}

impl FieldingControl {
    pub fn label(self) -> &'static str {
        match self {
            FieldingControl::Auto => "Auto",
            FieldingControl::Assisted => "Assisted",
            FieldingControl::Manual => "Manual",
        }
    }

    pub fn next(self) -> Self {
        match self {
            FieldingControl::Auto => FieldingControl::Assisted,
            FieldingControl::Assisted => FieldingControl::Manual,
            FieldingControl::Manual => FieldingControl::Auto,
        }
    }

    pub fn prev(self) -> Self {
        self.next().next()
    }
}

/// How much of the base running a human offense does by hand once the
/// ball is in play (settings BASE RUNNING row; one level for every human
/// player). The CPU's runners always read the play themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RunningControl {
    /// The runners run themselves: the stick never sends or holds the
    /// batter and the lead runner always makes his own read.
    Auto,
    /// The long-standing default plus overrides: the lead runner reads
    /// the play (and tags up) on his own unless the running-game button
    /// sends him or the manager's-call button holds him; the stick still
    /// sends (Down) or holds (Up) the batter.
    #[default]
    Assisted,
    /// Nobody takes an extra base or tags up unless sent: the lead runner
    /// holds until the running-game button sends him. The stick still
    /// sends or holds the batter.
    Manual,
}

impl RunningControl {
    pub fn label(self) -> &'static str {
        match self {
            RunningControl::Auto => "Auto",
            RunningControl::Assisted => "Assisted",
            RunningControl::Manual => "Manual",
        }
    }

    pub fn next(self) -> Self {
        match self {
            RunningControl::Auto => RunningControl::Assisted,
            RunningControl::Assisted => RunningControl::Manual,
            RunningControl::Manual => RunningControl::Auto,
        }
    }

    pub fn prev(self) -> Self {
        self.next().next()
    }
}

/// How the broadcast camera covers a game (`camera::Shot`; the camera
/// thread's study of The Show and Super Mega Baseball). Cycled from the
/// settings screen's CAMERA STYLE row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CameraStyle {
    /// The genre's common practice, and the default: the pitch is seen
    /// from the side the lone human plays (behind the pitcher when they
    /// pitch, behind the plate when they bat; two players share the
    /// batting view), and a live ball is covered by one continuous high
    /// camera behind home that pans and zooms to hold the ball, where it
    /// is coming down, the chasing fielder and the bag a throw is going
    /// to. It never cuts away mid-play, so screen-up stays centre field
    /// for the steering stick.
    #[default]
    Standard,
    /// The shot list this game shipped with: a cut to a single-subject
    /// shot for each beat (ball-follow, fielder cam, runner cam, base
    /// cam), and the strikeout, dive, crowd and pile-up shots.
    Cinematic,
}

impl CameraStyle {
    pub fn label(self) -> &'static str {
        match self {
            CameraStyle::Standard => "Standard",
            CameraStyle::Cinematic => "Cinematic",
        }
    }

    pub fn next(self) -> Self {
        match self {
            CameraStyle::Standard => CameraStyle::Cinematic,
            CameraStyle::Cinematic => CameraStyle::Standard,
        }
    }

    pub fn prev(self) -> Self {
        self.next()
    }
}

/// How hard the broadcast camera jolts on contact and off the wall
/// (`camera::CameraKick`). Reduce motion turns it off whatever this says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CameraShake {
    Off,
    Low,
    #[default]
    Full,
}

impl CameraShake {
    pub fn label(self) -> &'static str {
        match self {
            CameraShake::Off => "Off",
            CameraShake::Low => "Low",
            CameraShake::Full => "Full",
        }
    }

    /// The share of the authored kick this setting lets through.
    pub fn scale(self) -> f32 {
        match self {
            CameraShake::Off => 0.0,
            CameraShake::Low => 0.4,
            CameraShake::Full => 1.0,
        }
    }

    pub fn next(self) -> Self {
        match self {
            CameraShake::Off => CameraShake::Low,
            CameraShake::Low => CameraShake::Full,
            CameraShake::Full => CameraShake::Off,
        }
    }

    pub fn prev(self) -> Self {
        self.next().next()
    }
}

/// The steps the duel view's field of view can be nudged by (degrees): a
/// touch tighter, as authored, or up to ten degrees wider for players who
/// want more of the field around the pitch.
pub const DUEL_FOV_STEPS: [i8; 4] = [-5, 0, 5, 10];

/// The next (or previous) step of [`DUEL_FOV_STEPS`] from `deg`; a value
/// off the ladder (a hand-edited store) snaps to as authored.
pub fn cycle_duel_fov(deg: i8, right: bool) -> i8 {
    let n = DUEL_FOV_STEPS.len();
    let Some(i) = DUEL_FOV_STEPS.iter().position(|&d| d == deg) else {
        return 0;
    };
    DUEL_FOV_STEPS[if right { (i + 1) % n } else { (i + n - 1) % n }]
}

/// Which look the pitch trail wears (consumed by `game::fx`'s trail systems):
/// the classic fading path, or one of five interchangeable 3D styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PitchTrailStyle {
    /// The baseline: a fading path of motes tracing the pitch.
    #[default]
    Comet,
    /// Flickering flame cones drifting up off the seam.
    Fireball,
    /// Spinning ice shards falling away behind the ball.
    Frostbite,
    /// Glowing hoops the ball threads, expanding as they fade.
    NeonRings,
    /// Twinkling star motes that hang and shimmer.
    Stardust,
    /// Wobbling bubbles that rise, swell, and pop.
    Bubbles,
}

impl PitchTrailStyle {
    pub fn label(self) -> &'static str {
        match self {
            PitchTrailStyle::Comet => "Comet (fading path)",
            PitchTrailStyle::Fireball => "Fireball",
            PitchTrailStyle::Frostbite => "Frostbite",
            PitchTrailStyle::NeonRings => "Neon rings",
            PitchTrailStyle::Stardust => "Stardust",
            PitchTrailStyle::Bubbles => "Bubble stream",
        }
    }

    pub fn next(self) -> Self {
        match self {
            PitchTrailStyle::Comet => PitchTrailStyle::Fireball,
            PitchTrailStyle::Fireball => PitchTrailStyle::Frostbite,
            PitchTrailStyle::Frostbite => PitchTrailStyle::NeonRings,
            PitchTrailStyle::NeonRings => PitchTrailStyle::Stardust,
            PitchTrailStyle::Stardust => PitchTrailStyle::Bubbles,
            PitchTrailStyle::Bubbles => PitchTrailStyle::Comet,
        }
    }

    pub fn prev(self) -> Self {
        // 5 nexts = 1 prev in a 6-cycle.
        self.next().next().next().next().next()
    }
}

/// The adjustable trail colour — a named preset palette (cycled on the
/// settings screen) applied to the fading path and tinting every 3D style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrailColor {
    #[default]
    Ember,
    Gold,
    Venom,
    Ice,
    Royal,
    Rose,
    Frost,
}

impl TrailColor {
    pub fn label(self) -> &'static str {
        match self {
            TrailColor::Ember => "Ember",
            TrailColor::Gold => "Gold",
            TrailColor::Venom => "Venom",
            TrailColor::Ice => "Ice",
            TrailColor::Royal => "Royal",
            TrailColor::Rose => "Rose",
            TrailColor::Frost => "Frost",
        }
    }

    /// The preset's base colour (alpha is the trail systems' business).
    pub fn color(self) -> Color {
        match self {
            TrailColor::Ember => Color::srgb(1.0, 0.45, 0.15),
            TrailColor::Gold => Color::srgb(1.0, 0.85, 0.30),
            TrailColor::Venom => Color::srgb(0.45, 1.0, 0.35),
            TrailColor::Ice => Color::srgb(0.40, 0.85, 1.0),
            TrailColor::Royal => Color::srgb(0.65, 0.45, 1.0),
            TrailColor::Rose => Color::srgb(1.0, 0.45, 0.75),
            TrailColor::Frost => Color::srgb(0.95, 0.97, 1.0),
        }
    }

    pub fn next(self) -> Self {
        match self {
            TrailColor::Ember => TrailColor::Gold,
            TrailColor::Gold => TrailColor::Venom,
            TrailColor::Venom => TrailColor::Ice,
            TrailColor::Ice => TrailColor::Royal,
            TrailColor::Royal => TrailColor::Rose,
            TrailColor::Rose => TrailColor::Frost,
            TrailColor::Frost => TrailColor::Ember,
        }
    }

    pub fn prev(self) -> Self {
        // 6 nexts = 1 prev in a 7-cycle.
        self.next().next().next().next().next().next()
    }
}

/// The player's graphics-quality choice. `Auto` picks a tier for the device
/// it runs on; the fixed tiers force one. What each tier changes (MSAA,
/// shadow-map size, render scale) and the Auto heuristic live in
/// `game::quality`, which applies the resolved tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GraphicsQuality {
    #[default]
    Auto,
    Low,
    Medium,
    High,
}

impl GraphicsQuality {
    pub fn label(self) -> &'static str {
        match self {
            GraphicsQuality::Auto => "Auto",
            GraphicsQuality::Low => "Low",
            GraphicsQuality::Medium => "Medium",
            GraphicsQuality::High => "High",
        }
    }

    pub fn next(self) -> Self {
        match self {
            GraphicsQuality::Auto => GraphicsQuality::Low,
            GraphicsQuality::Low => GraphicsQuality::Medium,
            GraphicsQuality::Medium => GraphicsQuality::High,
            GraphicsQuality::High => GraphicsQuality::Auto,
        }
    }

    pub fn prev(self) -> Self {
        // 3 nexts = 1 prev in a 4-cycle.
        self.next().next().next()
    }
}

/// How tough the CPU opponent plays — the menu face of
/// [`crate::game::ai::CpuConfig::skill`], a stepped slider rather than a raw
/// float so every level is a value the economy has been exercised at.
/// `Normal` is the skill the balance sim and every e2e suite play at, so the
/// default changes nothing; the other steps sit evenly either side of it.
/// The CPU-vs-CPU economy can't arbitrate this one — `skill` sharpens both
/// CPU teams at once — so the steps are about how hard the CPU is for a
/// human, not about the league average.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Hard,
    Expert,
}

impl Difficulty {
    pub fn label(self) -> &'static str {
        match self {
            Difficulty::Easy => "Easy",
            Difficulty::Normal => "Normal",
            Difficulty::Hard => "Hard",
            Difficulty::Expert => "Expert",
        }
    }

    /// The `CpuConfig::skill` this step plays at (0.0 = easy, 1.0 = tough).
    /// Expert stops short of 1.0: at 1.0 the CPU hitter never chases and
    /// its pitcher's scatter bottoms out, which reads as a machine.
    pub fn skill(self) -> f32 {
        match self {
            Difficulty::Easy => 0.15,
            Difficulty::Normal => 0.4,
            Difficulty::Hard => 0.65,
            Difficulty::Expert => 0.9,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Difficulty::Easy => Difficulty::Normal,
            Difficulty::Normal => Difficulty::Hard,
            Difficulty::Hard => Difficulty::Expert,
            Difficulty::Expert => Difficulty::Easy,
        }
    }

    pub fn prev(self) -> Self {
        // 3 nexts = 1 prev in a 4-cycle.
        self.next().next().next()
    }
}

/// Everything the player can configure. Persisted on every change.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Batting style per player slot (index 0 = P1, 1 = P2).
    pub batting_style: [BattingStyle; 2],
    /// P1's touch swing mechanic — when not [`TouchScheme::Off`] it decides
    /// P1's effective batting style (`batting::style_for`), so the chosen
    /// mechanic and its grading adapter can never disagree. Serde-defaulted
    /// off so pre-touch stores load unchanged.
    #[serde(default)]
    pub touch_scheme: TouchScheme,
    /// How much fielding a human defense does by hand (serde-defaulted to
    /// Assisted, the control every store written before the option had).
    #[serde(default)]
    pub fielding: FieldingControl,
    /// How much base running a human offense does by hand (same default).
    #[serde(default)]
    pub running: RunningControl,
    /// The pitch trail's look — serde-defaulted so stores written before
    /// trails existed still load instead of resetting every option.
    #[serde(default)]
    pub pitch_trail: PitchTrailStyle,
    /// The trail's colour preset (same back-compat default).
    #[serde(default)]
    pub trail_color: TrailColor,
    /// Whether the floating strike-zone wireframe is drawn during the duel.
    /// Toggled from the pause board (**Z**) so either player can switch it
    /// mid-game; defaults on, serde-defaulted for old stores.
    #[serde(default = "default_true")]
    pub show_strike_zone: bool,
    /// Accessibility: suppress hit-stop, slow-mo, the camera kick, camera
    /// eases and whip pans, and the home-run orbit's sweep
    /// (`juice::motion_enabled` is the gate). Serde-defaulted off so old
    /// stores keep their other options.
    #[serde(default)]
    pub reduce_motion: bool,
    /// Graphics quality tier (serde-defaulted to Auto so old stores pick
    /// the device's tier instead of resetting every option).
    #[serde(default)]
    pub graphics: GraphicsQuality,
    /// CPU opponent difficulty (serde-defaulted to Normal so old stores
    /// keep the skill they have always played against).
    #[serde(default)]
    pub difficulty: Difficulty,
    /// The weather for the next game (menu **W**; serde-defaulted to Fair,
    /// the game's long-standing day).
    #[serde(default)]
    pub weather: crate::game::weather::Weather,
    /// How deep the outfield fences sit (menu **O**; serde-defaulted to the
    /// regulation park).
    #[serde(default)]
    pub fences: crate::game::weather::Fences,
    /// When the next game is played (menu **N**; serde-defaulted to the
    /// afternoon, the game's long-standing look).
    #[serde(default)]
    pub time_of_day: crate::game::weather::TimeOfDay,
    /// Which plays get an instant replay (serde-defaulted to big plays).
    #[serde(default)]
    pub replays: ReplayMode,
    /// How the camera covers the game (serde-defaulted to Standard, so a
    /// store written before the option existed plays the common-practice
    /// camera).
    #[serde(default)]
    pub camera_style: CameraStyle,
    /// How hard the camera jolts on contact (serde-defaulted to Full, the
    /// long-standing kick).
    #[serde(default)]
    pub camera_shake: CameraShake,
    /// Degrees added to the duel views' field of view, one of
    /// [`DUEL_FOV_STEPS`] (serde-defaulted to 0, as authored).
    #[serde(default)]
    pub duel_fov: i8,
    /// Master volume, 0.0..=1.0, applied via [`bevy::audio::GlobalVolume`].
    pub volume: f32,
    /// Regular-season length for the *next* short season (menu **L**; one
    /// of [`season::SEASON_LENGTHS`]). Serde-defaulted for old stores.
    #[serde(default = "default_season_length")]
    pub season_length: u32,
    /// The short season in progress (or just finished, until the next one
    /// starts) — schedule, results and final. Lives in the settings store
    /// so it survives a relaunch on both native and web.
    #[serde(default)]
    pub season: Option<Season>,
}

fn default_true() -> bool {
    true
}

fn default_season_length() -> u32 {
    season::DEFAULT_SEASON_LENGTH
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            batting_style: [BattingStyle::ClassicTiming; 2],
            touch_scheme: TouchScheme::default(),
            fielding: FieldingControl::default(),
            running: RunningControl::default(),
            pitch_trail: PitchTrailStyle::default(),
            trail_color: TrailColor::default(),
            show_strike_zone: true,
            reduce_motion: false,
            graphics: GraphicsQuality::default(),
            difficulty: Difficulty::default(),
            weather: Default::default(),
            fences: Default::default(),
            time_of_day: Default::default(),
            replays: ReplayMode::default(),
            camera_style: CameraStyle::default(),
            camera_shake: CameraShake::default(),
            duel_fov: 0,
            volume: 0.7,
            season_length: season::DEFAULT_SEASON_LENGTH,
            season: None,
        }
    }
}

impl Settings {
    /// Returns a copy with every field forced into its legal range —
    /// applied after deserializing untrusted stored data.
    pub fn clamped(&self) -> Self {
        let mut result = self.clone();
        result.volume = result.volume.clamp(0.0, 1.0);
        // A hand-edited lens nudge off the ladder plays as authored.
        if !DUEL_FOV_STEPS.contains(&result.duel_fov) {
            result.duel_fov = 0;
        }
        if !season::SEASON_LENGTHS.contains(&result.season_length) {
            result.season_length = season::DEFAULT_SEASON_LENGTH;
        }
        // A season this build can't continue is dropped, not half-played.
        if result.season.as_ref().is_some_and(|s| !s.is_valid()) {
            result.season = None;
        }
        result
    }
}

/// The fielding control `team` plays with: the setting for a human side,
/// always [`FieldingControl::Auto`] for the CPU (whose defense is the
/// automatic one the balance sim measures).
pub fn fielding_for(
    team: crate::game::Team,
    controllers: &crate::game::input::Controllers,
    settings: Option<&Settings>,
) -> FieldingControl {
    if controllers.source(team) == crate::game::input::InputSource::Cpu {
        return FieldingControl::Auto;
    }
    settings.map_or_else(FieldingControl::default, |s| s.fielding)
}

/// The base-running control `team` plays with: the setting for a human
/// side, `None` for the CPU, whose runner calls keep their own path (its
/// aim, the lead runner's read) exactly as the balance sim measures them.
pub fn running_for(
    team: crate::game::Team,
    controllers: &crate::game::input::Controllers,
    settings: Option<&Settings>,
) -> Option<RunningControl> {
    if controllers.source(team) == crate::game::input::InputSource::Cpu {
        return None;
    }
    Some(settings.map_or_else(RunningControl::default, |s| s.running))
}

/// localStorage key / file name shared by both stores.
#[allow(dead_code)]
const STORE_KEY: &str = "breakneck-baseball.settings";

#[cfg(not(target_arch = "wasm32"))]
fn store_path() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("BREAKNECK_SETTINGS_PATH") {
        return Some(p.into());
    }
    dirs::config_dir().map(|d| d.join("breakneck-baseball").join("settings.json"))
}

/// Reads persisted settings; any failure (missing, unreadable, corrupt)
/// falls back to defaults so a bad store can never brick startup. A store
/// that *exists but won't parse* is first preserved under the `.bak` key —
/// the reset is silent either way, but the player's old choices stay
/// recoverable instead of being overwritten by the next save. (No schema
/// `version` field yet: every change so far is additive and serde-defaulted;
/// add one at the first genuinely breaking rename.)
pub fn load_settings() -> Settings {
    let Some(text) = read_store() else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(s) => s.clamped(),
        Err(_) => {
            back_up_store(&text);
            Settings::default()
        }
    }
}

/// Best-effort persist; failures are logged, never fatal (a read-only FS or
/// blocked localStorage just means options reset next launch).
pub fn save_settings(s: &Settings) {
    let Ok(text) = serde_json::to_string_pretty(s) else {
        return;
    };
    if let Err(e) = write_store(&text) {
        warn!("settings not saved: {e}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_store() -> Option<String> {
    std::fs::read_to_string(store_path()?).ok()
}

/// Best-effort copy of an unparseable store to `<store>.bak` before the
/// defaults overwrite it.
#[cfg(not(target_arch = "wasm32"))]
fn back_up_store(text: &str) {
    if let Some(path) = store_path() {
        let _ = std::fs::write(path.with_extension("json.bak"), text);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_store(text: &str) -> Result<(), String> {
    let path = store_path().ok_or("no config directory")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(target_arch = "wasm32")]
fn read_store() -> Option<String> {
    local_storage()?.get_item(STORE_KEY).ok().flatten()
}

#[cfg(target_arch = "wasm32")]
fn write_store(text: &str) -> Result<(), String> {
    local_storage()
        .ok_or("no localStorage")?
        .set_item(STORE_KEY, text)
        .map_err(|_| "localStorage set_item failed".into())
}

/// Best-effort copy of an unparseable store to the `.bak` key before the
/// defaults overwrite it.
#[cfg(target_arch = "wasm32")]
fn back_up_store(text: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(&format!("{STORE_KEY}.bak"), text);
    }
}

/// Whether the settings screen is currently shown (toggled with **S** on
/// the main menu). A resource so menu systems can suppress their own
/// hotkeys while the screen is open.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
pub struct SettingsOpen(pub bool);

/// Loads persisted settings at startup, mirrors [`Settings::volume`] into
/// the audio mixer, and persists every change back to the store.
pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(load_settings())
            .init_resource::<SettingsOpen>()
            .init_resource::<screen::SettingsCursorRow>()
            // `MinimalPlugins` (used in tests) doesn't register `AudioPlugin`,
            // so `GlobalVolume` wouldn't otherwise exist; initializing it here
            // makes the plugin self-sufficient and harmless alongside the
            // real `AudioPlugin`, which also inserts it (default 1.0) before
            // `apply_volume` ever runs.
            .init_resource::<bevy::audio::GlobalVolume>()
            .add_systems(Update, (apply_volume, persist_settings))
            // The menu exists from startup and `MainMenu` is the initial
            // state, so the screen can be painted once here per the wasm UI
            // rule (see `subs.rs`) and shown/hidden by mutating children —
            // never despawned or respawned mid-session.
            .add_systems(Startup, screen::spawn_settings_screen)
            .add_systems(
                Update,
                (
                    screen::toggle_settings,
                    screen::edit_settings,
                    screen::tap_settings_row,
                    screen::paint_settings_screen,
                )
                    .chain()
                    // After the menu's chain: with the menu reading first, a
                    // pad East that closes this screen can never also be
                    // consumed as the menu's innings cycle in the same frame.
                    .after(crate::game::menu::MenuUpdateSet)
                    // And after the pause's keys: the pause menu opens this
                    // screen over a paused game (SETTINGS), and the pause
                    // stands down while it is up — so the Esc that closes
                    // the screen here is never also the pause's resume.
                    .after(crate::game::subs::PauseInputSet)
                    .run_if(in_state(GameState::MainMenu).or(in_state(GameState::Paused))),
            )
            // Defensive reset: `menu_select` is suppressed while the screen
            // is open (see `settings_closed`), so `MainMenu` can't normally
            // be left with the screen up — kept as a safety net regardless.
            .add_systems(OnExit(GameState::MainMenu), screen::close_settings_on_exit)
            .add_systems(OnExit(GameState::Paused), screen::close_settings_on_exit);
    }
}

/// Mirrors [`Settings::volume`] into the audio mixer. `is_changed` is true
/// on insertion, so the loaded value applies on the first frame too.
fn apply_volume(settings: Res<Settings>, mut volume: ResMut<bevy::audio::GlobalVolume>) {
    if settings.is_changed() {
        *volume = bevy::audio::GlobalVolume::new(bevy::audio::Volume::Linear(
            settings.volume.clamp(0.0, 1.0),
        ));
    }
}

/// Writes every change to the store — cheap (tiny JSON) and forgetting to
/// save is worse than the extra writes.
fn persist_settings(settings: Res<Settings>) {
    if settings.is_changed() && !settings.is_added() {
        save_settings(&settings);
    }
}

/// Menu hotkeys stand down while the settings screen is up — registered as
/// `.run_if(settings_closed)` on `cycle_options` and `menu_select` in
/// `menu.rs` so **S** doesn't fight T/F/I or the mode-select keys.
pub fn settings_closed(open: Res<SettingsOpen>) -> bool {
    !open.0
}

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
