//! Game variants — the data that makes a game of "baseball" *this* game.
//!
//! A [`Ruleset`] holds every countable threshold the rules engine reads, and a
//! [`FieldSpec`] holds the geometry, personnel, and presentation of the park.
//! Both are plain data, inserted as resources when a game starts, so adding a
//! new variant means adding a new definition here — not new systems. Home
//! plate is at the world origin with +Z toward the field in every variant;
//! all plate-local logic (pitching, swinging, cameras) is shared.

use bevy::math::{Vec2, Vec3};
use bevy::prelude::{Reflect, Resource};

use serde::{Deserialize, Serialize};

use crate::game::park::{ParkFile, Prop, Road, Zone};
use crate::game::rules::{HALF_DIAGONAL, PITCH_DISTANCE};

/// Standard-park set depth of the second baseman and shortstop: 44.5 m along
/// the plate axis at ±7 m, ~45 m (148 ft) from home — MLB second basemen set
/// 145–159 ft deep, per docs/BASEBALL.md.
const MIDDLE_INFIELD_DEPTH: f32 = 44.5;

/// Countable-rule knobs read by the rules engine and game flow, grouped so
/// the debug inspector renders each group as its own collapsible section.
#[derive(Resource, Clone, Debug, Reflect)]
pub struct Ruleset {
    pub counts: CountRules,
    pub batting: BattingTuning,
    pub pace: PaceTuning,
}

impl Ruleset {
    /// These rules as one fielder plays them: his throws at `arm` times the
    /// league [`PaceTuning::throw_speed`] (his `Ratings::arm_factor`), so
    /// every throw race he starts runs at his own arm.
    pub fn with_arm(&self, arm: f32) -> Ruleset {
        let mut rules = self.clone();
        rules.pace.throw_speed *= arm;
        rules
    }

    /// Paste-ready Rust lines for every field differing from `variant`'s
    /// defaults — the debug panel's tuning-session export.
    pub fn diff_literal(&self, variant: VariantId) -> String {
        let d = variant.rules();
        let mut out = String::new();
        macro_rules! diff {
            ($($path:ident).+) => {
                if self.$($path).+ != d.$($path).+ {
                    out.push_str(&format!(
                        concat!(stringify!($($path).+), ": {:?},\n"),
                        self.$($path).+
                    ));
                }
            };
        }
        diff!(counts.balls_per_walk);
        diff!(counts.strikes_per_out);
        diff!(counts.outs_per_half);
        diff!(counts.innings);
        diff!(counts.peg_outs);
        diff!(counts.peg_range_m);
        diff!(counts.steal_window_secs);
        diff!(batting.perfect_ms);
        diff!(batting.solid_ms);
        diff!(batting.foul_ms);
        diff!(batting.exit_weak);
        diff!(batting.exit_solid);
        diff!(batting.exit_perfect);
        diff!(batting.pull_yaw_per_ms);
        diff!(batting.cpu_timing_spread_ms);
        diff!(batting.pci_radius_m);
        diff!(pace.pitch_speed_scale);
        diff!(pace.runner_speed);
        diff!(pace.fielder_speed);
        diff!(pace.reaction_secs);
        diff!(pace.throw_speed);
        diff!(pace.throw_transfer_secs);
        diff!(pace.relay_transfer_secs);
        diff!(pace.hit_and_run_jump_secs);
        diff!(pace.stretch_grace_secs);
        diff!(pace.runner_margin_secs);
        diff!(pace.secondary_lead_frac);
        diff!(pace.tag_apply_secs);
        diff!(pace.send_aggression_secs);
        diff!(pace.throw_contest_secs);
        diff!(pace.result_secs);
        diff!(pace.ball_result_secs);
        diff!(pace.strike_result_secs);
        diff!(pace.foul_result_secs);
        diff!(pace.strikeout_result_secs);
        diff!(pace.walk_result_secs);
        diff!(pace.walkup_secs);
        diff!(pace.pickoff_cooldown_secs);
        diff!(pace.auto_throw_delay_secs);
        if out.is_empty() {
            out
        } else {
            format!("// VariantId::{:?} overrides:\n{}", variant, out)
        }
    }
}

/// Count thresholds and window rules.
#[derive(Clone, Debug, Reflect)]
pub struct CountRules {
    /// Balls that walk the batter.
    pub balls_per_walk: u32,
    /// Strikes that retire the batter.
    pub strikes_per_out: u32,
    /// Outs that end a half-inning.
    pub outs_per_half: u32,
    /// Regulation innings.
    pub innings: u32,
    /// Whether a batted ball landing near a fielder pegs the runner out
    /// (front-yard rules: outs by hitting the runner with the ball).
    pub peg_outs: bool,
    /// The longest throw that can still peg a runner (metres); past it the
    /// throw only gets the ball back in. Only read when `peg_outs` is set.
    pub peg_range_m: f32,
    /// Length of the pre-pitch steal window (seconds): with a runner able to
    /// steal, the pitch is held this long while the leadoff/pickoff duel
    /// runs. Zero disables the window.
    pub steal_window_secs: f32,
}

/// Batting-feel timing/contact tuning (see the batting-feel spec §2).
// ── Batting-feel timing/contact tuning (per docs/superpowers/specs/
// 2026-07-30-batting-feel-design.md §2) ────────────────────────────────
// `rules::contact_quality` maps a swing's timing error (milliseconds,
// signed: negative = early) to a `ContactQuality` using these windows —
// data, not code, so each variant can feel different without touching
// `game::rules`. The B7 balance harness is the tuning arbiter for these
// numbers: they start at the plan's defaults and only that harness
// should move them.
#[derive(Clone, Debug, Reflect)]
pub struct BattingTuning {
    /// |dt| at or under this many ms is a `ContactQuality::Perfect`.
    pub perfect_ms: f32,
    /// |dt| at or under this many ms (and over `perfect_ms`) is a
    /// `ContactQuality::Solid`.
    pub solid_ms: f32,
    /// |dt| at or under this many ms (and over `solid_ms`) is a
    /// `ContactQuality::FoulTip`; beyond it, a `ContactQuality::Whiff`.
    pub foul_ms: f32,
    /// Exit-speed multiplier for `ContactQuality::Weak` contact. Weak is
    /// never produced by these Classic windows — it's the Plan-C PCI
    /// adapter's window-shrink outcome — but the multiplier lives here so
    /// the adapter has a single place to tune it per variant.
    pub exit_weak: f32,
    /// Exit-speed multiplier for `ContactQuality::Solid` contact.
    pub exit_solid: f32,
    /// Exit-speed multiplier for `ContactQuality::Perfect` contact.
    pub exit_perfect: f32,
    /// Pull-side yaw offset (radians) applied per millisecond of signed
    /// timing error on Solid/Perfect contact.
    pub pull_yaw_per_ms: f32,
    /// Standard deviation (ms) of the CPU batter's swing-timing scatter.
    pub cpu_timing_spread_ms: f32,
    /// PCI cursor radius (metres) — where timing windows shrink to zero per spec §3.
    pub pci_radius_m: f32,
}

/// Speeds, delays, and race clocks — the game's pace. Defaults are the
/// long-standing module constants; `tests/balance_sim.rs` arbitrates changes.
#[derive(Clone, Debug, Reflect)]
pub struct PaceTuning {
    /// Scales every `PitchKind::speed()` at release (1.0 = the kind table).
    /// This is how the spec's `PITCH_SPEED` promotion lands: one dial for
    /// all five pitches instead of a fastball-only field.
    pub pitch_speed_scale: f32,
    /// Base-runner sprint speed (m/s) — was `rules::RUNNER_SPEED`.
    pub runner_speed: f32,
    /// Fielder sprint speed (m/s) — was `rules::FIELDER_SPEED`.
    pub fielder_speed: f32,
    /// First-step reaction delay for fielders and runners alike — was
    /// `rules::REACTION`.
    pub reaction_secs: f32,
    /// Throw flight speed (m/s) — was `rules::THROW_FLIGHT_SPEED`.
    pub throw_speed: f32,
    /// Glove-to-hand transfer time for a gather — was `rules::THROW_TRANSFER`.
    pub throw_transfer_secs: f32,
    /// Glove-to-hand transfer time for a relay — was `rules::RELAY_TRANSFER`.
    pub relay_transfer_secs: f32,
    /// Head start a hit-and-run jump gives every forced runner — was
    /// `rules::HIT_AND_RUN_JUMP`.
    pub hit_and_run_jump_secs: f32,
    /// Extra grace a sent batter gets stretching for the next base — was
    /// `rules::STRETCH_GRACE`.
    pub stretch_grace_secs: f32,
    /// Bang-bang margin: ties and near-ties go to the runner — was
    /// `rules::RUNNER_MARGIN`.
    pub runner_margin_secs: f32,
    /// How far (as a fraction of a base leg) a runner aboard is off his bag
    /// at contact — where his extra-base read starts.
    pub secondary_lead_frac: f32,
    /// Time to put a tag on a runner at a bag no force covers.
    pub tag_apply_secs: f32,
    /// How far a losing race a runner still gambles on when reading for the
    /// extra base or tagging from third.
    pub send_aggression_secs: f32,
    /// The latest (behind a sent runner) a throw still goes to his bag.
    pub throw_contest_secs: f32,
    /// Seconds the result banner lingers after a batted ball's call (and a
    /// pickoff) before the next pitch — was `flow::RESULT_SECS`. The pitch
    /// results have their own holds below (TODO 101); [`Self::result_secs_for`]
    /// picks the one a beat wants.
    pub result_secs: f32,
    /// Hold after a taken ball — the quietest beat, no dip.
    pub ball_result_secs: f32,
    /// Hold after a called or swinging strike, before the curtain.
    pub strike_result_secs: f32,
    /// Hold after a foul ball or tip, before the curtain.
    pub foul_result_secs: f32,
    /// Hold after strike three, before the curtain.
    pub strikeout_result_secs: f32,
    /// Hold after a walk, a plunking, or a run-out dropped third.
    pub walk_result_secs: f32,
    /// The walk-up hold between plate appearances before it dismisses
    /// itself (a batting-side action ends it sooner) — was `flow::WALKUP_SECS`.
    pub walkup_secs: f32,
    /// Minimum seconds between pickoff throws — was
    /// `flow::PICKOFF_COOLDOWN_SECS`.
    pub pickoff_cooldown_secs: f32,
    /// How long the holder waits for a manual throw before auto-throwing —
    /// was `fielding::AUTO_THROW_DELAY`.
    pub auto_throw_delay_secs: f32,
}

impl Default for PaceTuning {
    /// Sourced straight from the long-standing module constants they promote
    /// — this is the single source of truth those consts now feed, so the
    /// two can never quietly drift apart.
    fn default() -> Self {
        use crate::game::{fielding, flow, rules};
        Self {
            pitch_speed_scale: 1.0,
            runner_speed: rules::RUNNER_SPEED,
            fielder_speed: rules::FIELDER_SPEED,
            reaction_secs: rules::REACTION,
            throw_speed: rules::THROW_FLIGHT_SPEED,
            throw_transfer_secs: rules::THROW_TRANSFER,
            relay_transfer_secs: rules::RELAY_TRANSFER,
            hit_and_run_jump_secs: rules::HIT_AND_RUN_JUMP,
            stretch_grace_secs: rules::STRETCH_GRACE,
            runner_margin_secs: rules::RUNNER_MARGIN,
            secondary_lead_frac: rules::SECONDARY_LEAD_FRAC,
            tag_apply_secs: rules::TAG_APPLY,
            send_aggression_secs: rules::SEND_AGGRESSION,
            throw_contest_secs: rules::THROW_CONTEST,
            result_secs: flow::RESULT_SECS,
            ball_result_secs: flow::BALL_RESULT_SECS,
            strike_result_secs: flow::STRIKE_RESULT_SECS,
            foul_result_secs: flow::FOUL_RESULT_SECS,
            strikeout_result_secs: flow::STRIKEOUT_RESULT_SECS,
            walk_result_secs: flow::WALK_RESULT_SECS,
            walkup_secs: flow::WALKUP_SECS,
            pickoff_cooldown_secs: flow::PICKOFF_COOLDOWN_SECS,
            auto_throw_delay_secs: fielding::AUTO_THROW_DELAY,
        }
    }
}

impl PaceTuning {
    /// The hold a result pause shows for `beat`, before any curtain — the
    /// per-outcome table the reference footage calls for
    /// (docs/agent/SMB3-REFERENCE-NOTES.md §5 Plan B).
    pub fn result_secs_for(&self, beat: crate::game::flow::ResultBeat) -> f32 {
        use crate::game::flow::ResultBeat;
        match beat {
            ResultBeat::Ball => self.ball_result_secs,
            ResultBeat::Strike => self.strike_result_secs,
            ResultBeat::Foul => self.foul_result_secs,
            ResultBeat::Strikeout => self.strikeout_result_secs,
            ResultBeat::Walk => self.walk_result_secs,
            ResultBeat::Pickoff | ResultBeat::InPlay => self.result_secs,
        }
    }
}

/// Menu-selectable regulation game lengths.
pub const INNINGS_OPTIONS: [u32; 4] = [1, 3, 6, 9];

/// The next game-length option in the menu cycle (wraps; values not in the
/// list restart it).
pub fn next_innings(current: u32) -> u32 {
    match INNINGS_OPTIONS.iter().position(|&n| n == current) {
        Some(i) => INNINGS_OPTIONS[(i + 1) % INNINGS_OPTIONS.len()],
        None => INNINGS_OPTIONS[0],
    }
}

/// Field geometry and personnel. Home plate is implicitly at the origin.
/// Serde-ready: every park but the stadium is a park file (`game::park`).
#[derive(Resource, Clone, Debug, Reflect, Serialize, Deserialize)]
pub struct FieldSpec {
    /// Bases in running order (first base first); the last base leads home.
    pub base_positions: Vec<Vec3>,
    /// Pitching rubber sits at `(0, h, pitch_distance)`.
    pub pitch_distance: f32,
    /// Fair territory spans this angle (radians) each side of +Z.
    pub fair_half_angle: f32,
    /// Home-run fence distance down the foul lines.
    pub fence_line: f32,
    /// Home-run fence distance to straightaway centre.
    pub fence_center: f32,
    /// Scales the batted-ball outcome distance bands to the park's size.
    pub hit_scale: f32,
    /// Peg-out proximity: a low ball landing this close to a fielder beans the
    /// runner. Only consulted when [`Ruleset::peg_outs`] is set.
    pub peg_radius: f32,
    /// Defensive spawn spots *excluding* the pitcher, who always stands at
    /// the rubber. Length sets the fielder count; the team size is this + 1.
    pub fielder_positions: Vec<Vec3>,
    /// Umpire spawn spots. The first entry (behind the plate, z < 0) is the
    /// plate umpire, who crouches through the duel; the rest work the bases.
    /// Purely presentational — the rules module is the actual umpire.
    pub umpire_positions: Vec<Vec3>,
    /// Ball-reset radius: past this the ball is considered lost.
    pub bounds: f32,
    /// Broadcast-camera eye position for this park's size (wide framing,
    /// used while the ball is in play).
    pub broadcast_eye: Vec3,
    /// Broadcast-camera resting look-at point.
    pub broadcast_target: Vec3,
    /// Tight at-bat framing used during the pitch/swing duel (catcher POV,
    /// the default [`crate::game::camera::DuelView`]).
    pub duel_eye: Vec3,
    pub duel_target: Vec3,
    /// The reference "pitcher cam": behind and above the mound, looking out
    /// at the batter. Far enough from the plate that the catcher/plate
    /// umpire are never auto-hidden here — they're meant to stay in frame.
    pub behind_pitcher_eye: Vec3,
    pub behind_pitcher_target: Vec3,
    /// A tight zoom from behind and beside the batter's box, looking across
    /// the zone toward the pitcher — close enough behind the plate that the
    /// catcher (and the umpire behind him) sit in the sightline and get
    /// auto-hidden.
    pub batting_zoom_eye: Vec3,
    pub batting_zoom_target: Vec3,
    /// Which scenery routine dresses the set.
    pub scenery: Scenery,
    /// The park's zones (`game::park`): houses, hedges, backyards. Empty
    /// keeps the classic radial fence ([`crate::game::rules::fence_at`]) as
    /// the home-run line; a non-empty list calls home runs from the zones
    /// alone (`rules::classify_flight`), and its solid zones get colliders.
    #[serde(default)]
    pub zones: Vec<Zone>,
    /// What the park file draws besides the ground (`Scenery`): houses,
    /// fences, posts, trees. A prop naming a zone outcome is also a zone
    /// (added to [`Self::zones`] when the file loads).
    #[serde(default)]
    pub props: Vec<Prop>,
    /// The street the cars drive down, if the park has one.
    #[serde(default)]
    pub road: Option<Road>,
    /// Where a run scores, when that isn't home plate: the yard's corner
    /// post nearest the plate. The batter still bats from the origin; the
    /// last leg of the bases ends here. `None` scores at the plate.
    #[serde(default)]
    pub score_post: Option<Vec3>,
}

impl FieldSpec {
    /// Number of bases excluding home.
    pub fn base_count(&self) -> usize {
        self.base_positions.len()
    }

    /// Where a run scores: the [`Self::score_post`], else home plate.
    pub fn home_touch(&self) -> Vec3 {
        self.score_post.unwrap_or(Vec3::ZERO)
    }

    /// The bag at index `b` of the running order (0 = first base);
    /// `base_count()` (or past it) is where a run scores.
    pub fn bag(&self, b: usize) -> Vec3 {
        self.base_positions
            .get(b)
            .copied()
            .unwrap_or_else(|| self.home_touch())
    }

    /// Ground length of the leg that ends at bag `b` (`base_count()` = the
    /// scoring leg): from home plate for `b = 0`, else from bag `b − 1`.
    /// Every park measures its own legs; a regulation diamond's are all
    /// 90 ft, a front yard's are not.
    pub fn leg_len(&self, b: usize) -> f32 {
        let from = if b == 0 { Vec3::ZERO } else { self.bag(b - 1) };
        let to = self.bag(b);
        Vec2::new(to.x - from.x, to.z - from.z).length()
    }

    /// Ground distance run from bag `from` (`None` = the batter at the
    /// plate) through bag `to`, leg by leg. Zero when `to` is not ahead.
    pub fn run_len(&self, from: Option<usize>, to: usize) -> f32 {
        let start = from.map_or(0, |f| f + 1);
        (start..=to).map(|b| self.leg_len(b)).sum()
    }

    /// Players per side: the fielders plus the pitcher — also how many
    /// bat in the order (a 4-player yard game rotates four batters),
    /// capped at the roster's lineup.
    pub fn team_size(&self) -> u32 {
        ((self.fielder_positions.len() + 1) as u32).min(crate::game::rules::LINEUP_SIZE)
    }
}

/// Which spawn routine builds the surroundings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub enum Scenery {
    /// Classic ballpark: infield diamond, mound, foul poles, outfield wall.
    Stadium,
    /// Suburban lot: lawn, street, sidewalks, houses, hedges.
    FrontYard,
}

/// The selectable variants, cycled on the main menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VariantId {
    #[default]
    Standard,
    /// The first park file: the Picket Fence Yard.
    FrontYard,
    /// Any further park file, by its index in [`crate::game::park::PARK_FILES`].
    Park(u8),
}

impl VariantId {
    /// The next variant in the menu cycle (wraps).
    pub fn next(self) -> VariantId {
        let count = crate::game::park::PARK_FILES.len();
        let after = |i: usize| {
            if i + 1 < count {
                VariantId::Park((i + 1) as u8)
            } else {
                VariantId::Standard
            }
        };
        match self {
            VariantId::Standard if count > 0 => VariantId::FrontYard,
            VariantId::Standard => VariantId::Standard,
            VariantId::FrontYard => after(0),
            VariantId::Park(i) => after(i as usize),
        }
    }

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            VariantId::Standard => "Classic Stadium",
            _ => self.park().map_or("Park", |p| p.name.as_str()),
        }
    }

    /// The rule thresholds for this variant.
    pub fn rules(self) -> Ruleset {
        match self {
            VariantId::Standard => Ruleset {
                counts: CountRules {
                    balls_per_walk: 4,
                    strikes_per_out: 3,
                    outs_per_half: 3,
                    innings: 9,
                    peg_outs: false,
                    peg_range_m: 0.0,
                    steal_window_secs: 1.5,
                },
                batting: BattingTuning {
                    perfect_ms: 40.0,
                    solid_ms: 90.0,
                    foul_ms: 130.0,
                    exit_weak: 0.65,
                    exit_solid: 0.95,
                    exit_perfect: 1.28,
                    pull_yaw_per_ms: 0.006,
                    cpu_timing_spread_ms: 195.0,
                    pci_radius_m: 0.20,
                },
                pace: PaceTuning::default(),
            },
            // A park file's rules: Standard's, with the file's changes.
            VariantId::FrontYard | VariantId::Park(_) => {
                let park = self.park().expect("a park variant has a park file");
                let mut rules = VariantId::Standard.rules();
                let o = &park.rules;
                if let Some(v) = o.innings {
                    rules.counts.innings = v;
                }
                if let Some(v) = o.peg_outs {
                    rules.counts.peg_outs = v;
                }
                if let Some(v) = o.peg_range_m {
                    rules.counts.peg_range_m = v;
                }
                if let Some(v) = o.steal_window_secs {
                    rules.counts.steal_window_secs = v;
                }
                if let Some(v) = o.throw_transfer_secs {
                    rules.pace.throw_transfer_secs = v;
                }
                if let Some(v) = o.exit_scale {
                    rules.batting.exit_solid *= v;
                    rules.batting.exit_perfect *= v;
                }
                rules
            }
        }
    }

    /// The park definition for this variant.
    pub fn field(self) -> FieldSpec {
        match self {
            VariantId::Standard => FieldSpec {
                // Regulation diamond: 90 ft base paths mean each bag sits
                // HALF_DIAGONAL (27.43/√2 m) off-axis — matching the dirt
                // infield drawn in `game::field`. The behind-home cameras render
                // world −X on screen-right, so first base lives at −X (the
                // right-field line as the viewer sees it).
                base_positions: vec![
                    Vec3::new(-HALF_DIAGONAL, 0.0, HALF_DIAGONAL),
                    Vec3::new(0.0, 0.0, HALF_DIAGONAL * 2.0),
                    Vec3::new(HALF_DIAGONAL, 0.0, HALF_DIAGONAL),
                ],
                pitch_distance: PITCH_DISTANCE,
                fair_half_angle: std::f32::consts::FRAC_PI_4,
                fence_line: 100.0,
                fence_center: 122.0,
                hit_scale: 1.0,
                peg_radius: 0.0,
                fielder_positions: vec![
                    Vec3::new(0.0, 0.0, -1.5),                           // catcher
                    Vec3::new(-HALF_DIAGONAL, 0.0, HALF_DIAGONAL - 3.0), // first base
                    // Middle infielders play on the outfield grass behind
                    // the bag, ~148 ft (45 m) deep per docs/BASEBALL.md —
                    // in front of the base path they could not get back on
                    // the soft flares that dropped behind them.
                    Vec3::new(-7.0, 0.0, MIDDLE_INFIELD_DEPTH), // second base
                    Vec3::new(7.0, 0.0, MIDDLE_INFIELD_DEPTH),  // shortstop
                    Vec3::new(HALF_DIAGONAL, 0.0, HALF_DIAGONAL - 3.0), // third base
                    // MLB-average outfield depth, per docs/BASEBALL.md:
                    // corners ~294 ft (89.6 m), centre 318 ft (96.9 m). The
                    // old 94 m / 110 m spots left a 30 m hole behind the
                    // infield that turned bloops into doubles.
                    Vec3::new(38.2, 0.0, 81.1), // left field (screen left = +X)
                    Vec3::new(0.0, 0.0, 96.9),  // centre field
                    Vec3::new(-38.2, 0.0, 81.1), // right field
                ],
                // A full crew: behind the plate, outside each line at first
                // and third, and behind the keystone for the middle.
                umpire_positions: vec![
                    Vec3::new(0.0, 0.0, -3.0),
                    Vec3::new(-HALF_DIAGONAL - 3.0, 0.0, HALF_DIAGONAL + 2.0),
                    Vec3::new(0.0, 0.0, HALF_DIAGONAL * 2.0 + 4.0),
                    Vec3::new(HALF_DIAGONAL + 3.0, 0.0, HALF_DIAGONAL + 2.0),
                ],
                bounds: 220.0,
                broadcast_eye: Vec3::new(0.0, 13.0, -21.0),
                broadcast_target: Vec3::new(0.0, 1.2, 9.0),
                // The catcher's own point of view, tilted down onto the
                // batter: the lens sits at his crouched eye height (~1.44 m
                // — the rig is authored 1.85 m tall, head centred at
                // Blender Z=1.66 standing, and `CatcherCrouch` translates
                // the Hips chain down 0.22 m), looking down toward the
                // plate so the batter's *entire* body — spikes to helmet —
                // fills 80–90% of the screen height
                // (`camera::catcher_pov_frames_the_full_batter_at_80_to_90_percent`
                // is the arbiter; the low target is the downward tilt that
                // keeps his feet in frame). The eye now sits at z=-1.2,
                // fractionally *inside* the catcher's silhouette (his
                // capsule's forward surface is ~z=-1.1), which is why
                // `camera::hide_occluders` hides the catcher outright in
                // this view for as long as the duel framing holds.
                // The eye also sits 0.4 m toward first base (away from the
                // right-handed batter's box at x=+0.7): at 2560-wide the
                // dead-centre framing let the batter fill a third of the
                // screen and shade the zone; the small lateral step keeps
                // him large but clears the zone box and the pitcher
                // (playtest 2026-08-20, TODO 9).
                // The half-step closer (z −1.2 → −1.15) pays back the
                // distance the lateral step added, keeping the 80–90%
                // batter-height contract intact.
                duel_eye: Vec3::new(-0.4, 1.4, -1.15),
                duel_target: Vec3::new(0.0, 0.2, 4.0),
                // The pitcher cam (the Standard camera style's pitching
                // view): over the pitcher's shoulder, 5 m behind and 1 m
                // beside the rubber (z=`pitch_distance`) and above his
                // head, aimed at the middle of the zone through a long lens
                // (`BEHIND_PITCHER_FOV`) — The Show's default "Pitcher"
                // camera. The pitcher's head and shoulders sit low on the
                // screen-left side, clear of the zone, and the batter fills
                // about a fifth of the screen height (pinned by
                // `framing::tests::behind_pitcher_frames_batter_zone_and_pitcher`).
                // The catcher (z=-1.5) and plate umpire (z=-3.0) are ~23 m
                // from the eye, far outside the near-eye occlusion cone
                // (`OCCLUSION_NEAR`), so they stay visible.
                behind_pitcher_eye: Vec3::new(1.0, 2.9, PITCH_DISTANCE + 5.0),
                behind_pitcher_target: Vec3::new(0.0, 0.5, 0.0),
                // The default duel view (TODO 100): the reference batting
                // shot — 2 m behind the plate at the batter's chest height,
                // a small step toward his box, looking down the pipe with
                // a slight downward tilt. Composition contract, pinned by
                // `camera::batting_zoom_frames_the_batter_and_centres_the_zone`:
                // the batter fills 75–90% of the screen height on the
                // screen-left third (his back to the lens, so the swing's
                // whole arc is visible beside the ball's path), the zone
                // box sits at screen centre, the pitcher's release point
                // above it, and the ball *grows* toward the lens instead of
                // streaking across it. The catcher (z=-1.5, half a metre
                // ahead of the eye) sits in the sightline and is auto-hidden
                // (see `camera::hide_occluders`); the plate umpire (z=-3.0)
                // is behind the eye. Per docs/agent/SMB3-REFERENCE-NOTES.md §2.1.
                batting_zoom_eye: Vec3::new(0.2, 1.25, -2.0),
                batting_zoom_target: Vec3::new(-0.15, 0.6, 6.0),
                scenery: Scenery::Stadium,
                zones: Vec::new(),
                props: Vec::new(),
                road: None,
                score_post: None,
            },
            // Every other park is a park file (`game::park`,
            // `src/game/core/parks/`).
            VariantId::FrontYard | VariantId::Park(_) => self
                .park()
                .expect("a park variant has a park file")
                .field
                .clone(),
        }
    }

    /// The park file behind this variant (`None` for the stadium).
    pub fn park(self) -> Option<&'static ParkFile> {
        let parks = crate::game::park::parks();
        match self {
            VariantId::Standard => None,
            VariantId::FrontYard => parks.first(),
            VariantId::Park(i) => parks.get(i as usize),
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "variant.test.rs"]
mod tests;
