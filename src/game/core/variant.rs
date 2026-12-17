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

use crate::game::park::{Zone, ZoneOutcome};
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
#[derive(Resource, Clone, Debug, Reflect)]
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
    pub zones: Vec<Zone>,
    /// Where a run scores, when that isn't home plate: the yard's corner
    /// post nearest the plate. The batter still bats from the origin; the
    /// last leg of the bases ends here. `None` scores at the plate.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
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
    FrontYard,
}

impl VariantId {
    /// The next variant in the menu cycle (wraps).
    pub fn next(self) -> VariantId {
        match self {
            VariantId::Standard => VariantId::FrontYard,
            VariantId::FrontYard => VariantId::Standard,
        }
    }

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            VariantId::Standard => "Classic Stadium",
            VariantId::FrontYard => "Front Yard",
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
            // Kid's rules: short games, outs by pegging the runner.
            VariantId::FrontYard => Ruleset {
                counts: CountRules {
                    balls_per_walk: 4,
                    strikes_per_out: 3,
                    outs_per_half: 3,
                    innings: 3,
                    peg_outs: true,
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
                score_post: None,
            },
            // A front lawn: four bases across the lawn corners, the defense
            // strung out over the sidewalks and the neighbours' yards, and a
            // home run means clearing the houses across the street.
            VariantId::FrontYard => FieldSpec {
                // Running order sweeps screen-right (−X) to screen-left (+X),
                // mirroring the stadium's first-base-at-−X convention.
                base_positions: vec![
                    Vec3::new(-8.0, 0.0, 6.0),
                    Vec3::new(-10.0, 0.0, 14.0),
                    Vec3::new(10.0, 0.0, 14.0),
                    Vec3::new(8.0, 0.0, 6.0),
                ],
                pitch_distance: 10.0,
                fair_half_angle: 55.0_f32.to_radians(),
                fence_line: 38.0,
                fence_center: 48.0,
                hit_scale: 0.4,
                peg_radius: 4.5,
                fielder_positions: vec![
                    Vec3::new(12.0, 0.0, 20.0),  // right sidewalk
                    Vec3::new(-12.0, 0.0, 20.0), // left sidewalk
                    Vec3::new(0.0, 0.0, 34.0),   // across-the-street yard
                ],
                // A kid's game gets one grown-up calling it from the lawn.
                umpire_positions: vec![Vec3::new(0.0, 0.0, -2.2)],
                bounds: 90.0,
                broadcast_eye: Vec3::new(0.0, 7.0, -12.0),
                broadcast_target: Vec3::new(0.0, 1.0, 5.0),
                // No catcher on the lawn (see `fielder_positions` above —
                // none sits at z<0); the lone plate umpire (z=-2.2, front
                // surface ~z=-1.8) stays behind the eye at z=-1.25, so
                // nothing needs hiding here. Same full-body batter framing
                // contract as Standard's `duel_eye` (80–90% of screen
                // height, camera test is the arbiter), scaled a touch lower
                // for the lawn's cosier geometry.
                // Same 0.35 m step toward first as Standard (TODO 9), sized
                // down with the lawn, with the same half-step closer to keep
                // the batter-height contract.
                duel_eye: Vec3::new(-0.35, 1.3, -1.2),
                duel_target: Vec3::new(0.0, 0.3, 4.0),
                // Standard's pitcher cam over the shorter lawn pitch
                // distance: the same over-the-shoulder offset from the
                // rubber, so the pitcher frames the same; the batter, nearer,
                // reads a little larger. The sole umpire (z=-2.2) stays well
                // outside the near-eye occlusion cone.
                behind_pitcher_eye: Vec3::new(1.0, 2.9, 10.0 + 5.0),
                behind_pitcher_target: Vec3::new(0.0, 0.5, 0.0),
                // Same composition contract as Standard's `batting_zoom_eye`
                // (the camera test is the arbiter) and the same eye: the
                // batter's geometry is identical in both parks. The lone
                // plate umpire (z=-2.2, no catcher on the lawn) sits right
                // at this lens, so the lens-brush rule in
                // `camera::hide_occluders` hides him for the duel.
                batting_zoom_eye: Vec3::new(0.2, 1.25, -2.0),
                batting_zoom_target: Vec3::new(-0.15, 0.6, 6.0),
                scenery: Scenery::FrontYard,
                zones: front_yard_zones(),
                score_post: None,
            },
        }
    }
}

// ── Front yard layout ─────────────────────────────────────────────────────────

/// One house on the front-yard set: walls plus a roof slab. The scenery
/// (`present::field::stadium::spawn_front_yard`) draws exactly these boxes
/// and [`front_yard_zones`] turns the same numbers into zones, so what the
/// ball hits is what the player sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct YardHouse {
    /// Footprint centre (x, z).
    pub x: f32,
    pub z: f32,
    /// Wall box: width (X), height (Y), depth (Z).
    pub walls: Vec3,
    /// Roof slab: width, thickness, depth; sits centred at `roof_y`.
    pub roof: Vec3,
    pub roof_y: f32,
    /// Across the street (in the field of play) rather than behind home.
    pub across_street: bool,
    /// Painted like the neighbours' houses (blue-grey) rather than ours.
    pub neighbour_paint: bool,
}

const fn across(x: f32, neighbour_paint: bool) -> YardHouse {
    YardHouse {
        x,
        z: 44.0,
        walls: Vec3::new(14.0, 5.5, 7.0),
        roof: Vec3::new(15.0, 1.2, 8.0),
        roof_y: 6.2,
        across_street: true,
        neighbour_paint,
    }
}

/// The houses on the front-yard set: our house and its neighbours behind
/// home, and the row across the street whose roofs are the home-run line.
pub const FRONT_YARD_HOUSES: [YardHouse; 8] = [
    YardHouse {
        x: 0.0,
        z: -16.5,
        walls: Vec3::new(14.0, 5.0, 7.0),
        roof: Vec3::new(15.0, 1.2, 8.0),
        roof_y: 5.6,
        across_street: false,
        neighbour_paint: false,
    },
    YardHouse {
        x: -30.0,
        z: -16.5,
        walls: Vec3::new(12.0, 5.0, 7.0),
        roof: Vec3::new(13.0, 1.2, 8.0),
        roof_y: 5.6,
        across_street: false,
        neighbour_paint: true,
    },
    YardHouse {
        x: 30.0,
        z: -16.5,
        walls: Vec3::new(12.0, 5.0, 7.0),
        roof: Vec3::new(13.0, 1.2, 8.0),
        roof_y: 5.6,
        across_street: false,
        neighbour_paint: true,
    },
    across(-44.0, false),
    across(-22.0, true),
    across(0.0, true),
    across(22.0, true),
    across(44.0, false),
];

/// The front yard's side hedges: (centre, size).
pub const FRONT_YARD_HEDGES: [(Vec3, Vec3); 2] = [
    (Vec3::new(16.0, 0.5, 10.0), Vec3::new(0.8, 1.0, 16.0)),
    (Vec3::new(-16.0, 0.5, 10.0), Vec3::new(0.8, 1.0, 16.0)),
];

/// Where the backyards behind the row across the street begin: past the
/// houses' back eaves. A fly that reaches them — over a roof or between two
/// houses — is gone.
pub const FRONT_YARD_BACKYARD_Z: f32 = 48.0;

/// The front yard's zones: every house (walls and roof) is solid; the row
/// across the street is the home-run line, as are the backyards behind it;
/// our own houses behind home and the hedges are solid but in play.
pub fn front_yard_zones() -> Vec<Zone> {
    let mut zones = Vec::new();
    for (i, h) in FRONT_YARD_HOUSES.iter().enumerate() {
        let outcome = if h.across_street {
            ZoneOutcome::HomeRun
        } else {
            ZoneOutcome::InPlay
        };
        zones.push(Zone::block(
            format!("house {i} walls"),
            Vec3::new(h.x, 0.0, h.z),
            h.walls,
            outcome,
            true,
        ));
        let mut roof = Zone::block(
            format!("house {i} roof"),
            Vec3::new(h.x, 0.0, h.z),
            h.roof,
            outcome,
            true,
        );
        roof.y_min = h.roof_y - h.roof.y / 2.0;
        roof.y_max = h.roof_y + h.roof.y / 2.0;
        zones.push(roof);
    }
    for (i, (center, size)) in FRONT_YARD_HEDGES.iter().enumerate() {
        zones.push(Zone::block(
            format!("hedge {i}"),
            *center,
            *size,
            ZoneOutcome::InPlay,
            true,
        ));
    }
    let mut backyards = Zone::block(
        "backyards",
        Vec3::new(0.0, 0.0, FRONT_YARD_BACKYARD_Z + 100.0),
        Vec3::new(200.0, 1000.0, 200.0),
        ZoneOutcome::HomeRun,
        false,
    );
    backyards.y_min = 0.0;
    zones.push(backyards);
    zones
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "variant.test.rs"]
mod tests;
