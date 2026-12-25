//! Pure baseball rules — no ECS systems, no physics engine, fully unit-tested.
//!
//! Everything in this module is a plain function over plain data: given the
//! current count/bases/score and an input (a batted-ball velocity, a called
//! pitch), it mutates the state and reports what happened. `game::flow` owns
//! the real-time state machine and translates these results into banners and
//! phase transitions; this module owns the *rules of baseball* and the
//! *balance constants* that make the arcade game fair.

use bevy::math::Vec3;
use bevy::prelude::Resource;

use crate::game::Team;

mod advance;
mod contact;
mod count;
mod defense;
mod live_run;
mod pitch;
mod predict;
mod resolve;
mod steal;
#[cfg(test)]
mod test_support;

pub use advance::*;
pub use contact::*;
pub use count::*;
pub use defense::*;
pub use live_run::*;
pub use pitch::*;
pub use predict::*;
pub use resolve::*;
pub use steal::*;

// ── Field geometry constants ──────────────────────────────────────────────────
// Pure geometry, hoisted here (rather than read from `present::field`) so
// `core` never reaches upward into a higher layer for a plain number — see
// docs/superpowers/specs/2026-08-19-layered-refactor-design.md, "Sanctioned
// layer back-references". `present::field` and `sim::ball` re-export these
// under their original names via `pub use` so no call site changed.

/// Distance between consecutive bases (90 ft). `present::field::BASE_DISTANCE`
/// re-exports this under its original name via `pub use` so the two literals
/// can never drift apart (see the invariant `present::field::stadium` derives
/// from it).
pub const BASE_DISTANCE_M: f32 = 27.43;
/// Home plate → pitching rubber (60.5 ft).
pub const PITCH_DISTANCE: f32 = 18.44;
/// Half the base-path diagonal, used to place second base along the Z axis.
pub const HALF_DIAGONAL: f32 = BASE_DISTANCE_M * std::f32::consts::SQRT_2 / 2.0;

// ── Tuning constants ──────────────────────────────────────────────────────────

/// Gravity magnitude used for landing-point prediction (matches Rapier default).
pub const GRAVITY: f32 = 9.81;
/// Approximate batted-ball contact height (metres).
const CONTACT_HEIGHT: f32 = 0.6;

/// Nominal fastball speed (m/s) — roughly 85 mph.
pub const PITCH_SPEED: f32 = 38.0;

/// Home plate half-width (17 in across the front / 2 — docs/BASEBALL.md).
/// The single source of truth: `game::field` builds the plate slab and the
/// drawn zone from it, and the called zone below adds the ball allowance.
pub const PLATE_HALF_WIDTH_M: f32 = 0.216;
/// Official ball radius — the canonical definition; `ball::BALL_RADIUS` is a
/// `pub use` shim pointing back here (the values were already identical, so
/// Task 15 collapsed the former duplicate into this one const).
pub const BALL_RADIUS_M: f32 = 0.037;
/// Horizontal half-width of the *called* strike zone (metres from plate
/// centre): the plate plus the rulebook's "any part of the ball" allowance
/// (Official Baseball Rules, STRIKE (b) — docs/BASEBALL.md "Strike zone").
/// The drawn zone is the bare plate width; a pitch grazing the drawn frame
/// is still a strike by exactly its own radius, as in real life. Public so
/// the field can draw the zone the umpire actually calls.
pub const ZONE_HALF_WIDTH: f32 = PLATE_HALF_WIDTH_M + BALL_RADIUS_M;
/// Aim-space → world-x handedness: aim +x (screen/stick right, the
/// first-base side) is world −X. The one encoding of the flip the layer
/// docs call "`aim.x` is negated in the pitch/hit mappings" — pitch
/// targeting, hit spray, PCI steering, throw direction, and the touch
/// pad's absolute cursor all route through here, so the convention can
/// never half-flip.
pub const fn aim_to_world_x(aim_x: f32) -> f32 {
    -aim_x
}
/// The stick deflection below which an aim means nothing — shared by the
/// manual throw selector ([`aimed_base`]), the chaser steer, and the touch
/// translator's "a drag owns the aim" guard, so an input-feel retune edits
/// one number instead of hunting bare `0.5`s.
pub const AIM_DEADZONE: f32 = 0.5;
/// Aim-space → zone-plane height: aim −1..+1 spans the called zone bottom
/// to top. [`aim_to_world_x`]'s vertical sibling — the Zone Pad's absolute
/// cursor and the PCI resting spot both map through the zone span, and a
/// rulebook-height change must move them together.
pub fn aim_to_zone_y(aim_y: f32) -> f32 {
    ZONE_LOW + (aim_y + 1.0) * 0.5 * (ZONE_HIGH - ZONE_LOW)
}
/// Rig landmarks measured off the authored skeleton (tools/build_player.py,
/// 1 unit = 1 m, feet at 0): the spine bone's shoulder line (its tail, and
/// the torso block's top edge), the top of the hip block — where the
/// uniform pants start — and the knee joint (UpperLeg tail / LowerLeg head).
const RIG_SHOULDER_TOP_M: f32 = 1.50;
const RIG_PANTS_TOP_M: f32 = 1.05;
const RIG_KNEE_M: f32 = 0.50;
/// Zone floor: just below the rig's kneecap (docs/BASEBALL.md "Strike
/// zone" — "the hollow beneath the kneecap").
pub const ZONE_LOW: f32 = RIG_KNEE_M - 0.05;
/// Zone ceiling: the rulebook midpoint between the top of the shoulders
/// and the top of the uniform pants, both read off the rig itself rather
/// than generic human proportions (docs/BASEBALL.md).
pub const ZONE_HIGH: f32 = (RIG_SHOULDER_TOP_M + RIG_PANTS_TOP_M) / 2.0;

/// A caught fly at least this far out (scaled by [`FieldSpec::hit_scale`])
/// lets the runner on second tag and take third. The runner on third races
/// the throw home instead ([`read_tag_up`]).
const TAG_UP_MIN_DIST: f32 = 65.0;

// ── Live-play race constants ──────────────────────────────────────────────────
// The outcome of a ball in play is decided *during* the play by kinematic
// races between the live simulation and these speeds — never at contact.

// These are now read live off `Ruleset.pace` (see [`crate::game::variant::PaceTuning`])
// by every function below — the values here only remain as `PaceTuning::default()`'s
// source of truth, so `pub(crate)` (not `pub`) is enough.
/// Base-runner sprint speed (m/s) — shared with the runner rigs so the
/// animation and the umpire agree.
pub(crate) const RUNNER_SPEED: f32 = 7.5;
/// Fielder sprint speed — matches the fielding choreography's chase speed.
pub(crate) const FIELDER_SPEED: f32 = 7.0;
/// First-step reaction delay for fielders and runners alike.
pub(crate) const REACTION: f32 = 0.35;
/// Throw flight speed and glove-to-hand transfer time.
pub(crate) const THROW_FLIGHT_SPEED: f32 = 27.0;
pub(crate) const THROW_TRANSFER: f32 = 0.5;
/// A relay (catch-and-rethrow at a bag) turns faster than a gather.
pub(crate) const RELAY_TRANSFER: f32 = 0.3;
/// Head start a hit-and-run jump gives every forced runner (they broke with
/// the windup, not at contact).
pub(crate) const HIT_AND_RUN_JUMP: f32 = 1.6;
/// Extra grace a sent batter gets stretching for the next base — the throw
/// is usually going somewhere else, so the race is softer than the walk.
pub(crate) const STRETCH_GRACE: f32 = 0.9;
/// Bang-bang margin: ties and near-ties go to the runner.
pub(crate) const RUNNER_MARGIN: f32 = 0.35;
/// A runner aboard is this fraction of a base leg off his bag when the ball
/// is put in play (primary lead plus the shuffle of the secondary lead), so
/// his extra-base read starts that far down the line.
pub(crate) const SECONDARY_LEAD_FRAC: f32 = 0.16;
/// How far toward the next bag (fraction of a base leg) a runner goes on a
/// ball in the air with fewer than two out: halfway, where he can still get
/// back if it's caught (docs/BASEBALL.md, "Fewer than two outs, catchable
/// fly — go halfway"). His extra-base read restarts from here once it drops.
pub(crate) const HALFWAY_FRAC: f32 = 0.5;
/// A play at a bag no force covers needs a tag: the receiver gloves the
/// throw and still has to put it on the sliding runner.
pub(crate) const TAG_APPLY: f32 = 0.3;
/// How far a losing race a runner (and his coach) will still gamble on when
/// reading for the extra base or tagging from third — the band where the
/// throw cuts him down.
pub(crate) const SEND_AGGRESSION: f32 = 0.3;
/// A throw arriving more than this long after a sent runner isn't worth
/// making: the fielder throws ahead of the batter instead.
pub(crate) const THROW_CONTEST: f32 = 0.8;
/// Gathers beyond this radius (scaled by hit_scale) concede first base — the
/// out at first is only contested on infield balls. Sized to the grass line,
/// ~95 ft from the mound centre (per docs/BASEBALL.md "Dirt, grass, and
/// mowing"), i.e. ~47 m from the plate: the middle infielders stand ~36 m
/// out, so the old 30 m gate turned every hot grounder they ranged back on
/// into an uncontested single (2026-10 realism harness: 205 of 302).
const INFIELD_GATHER_RADIUS: f32 = 47.0;
/// A catch closer to home than this (scaled) is an infield pop.
const POP_RADIUS: f32 = 30.0;

/// Where the ball rests before each pitch (top of the mound / rubber).
pub fn mound_reset_pos(pitch_distance: f32) -> Vec3 {
    Vec3::new(0.0, BALL_RADIUS_M + 0.25, pitch_distance)
}

// ── Data ──────────────────────────────────────────────────────────────────────

/// One player on the bases (or the batter, who becomes one on contact): what
/// the races need to know about him. `speed` is a 20–80 scouting grade, 50
/// the league average (per docs/BASEBALL.md, "Player ratings").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Runner {
    pub speed: u8,
}

impl Runner {
    /// A league-average runner — what every runner was before ratings, and
    /// what [`Bases::set`] still places.
    pub const AVERAGE: Runner = Runner { speed: 50 };

    /// His sprint speed as a multiple of the league average: each 10 grade
    /// points is one standard deviation of MLB sprint speed, about 6% (27
    /// ft/s average, σ ≈ 1.5 ft/s), so a 20 runs at 82% and an 80 at 118%.
    pub fn speed_factor(self) -> f32 {
        1.0 + (self.speed.clamp(20, 80) as f32 - 50.0) * 0.006
    }
}

impl Default for Runner {
    fn default() -> Self {
        Runner::AVERAGE
    }
}

/// Who is on the bases, in running order (index 0 = first base). All
/// runners belong to the batting team. The base count comes from the field
/// variant. Also holds the batter at the plate, who becomes a runner on
/// contact, so a race can time him at his own speed. Used by base-running
/// rules and the HUD diamond.
#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct Bases {
    runners: Vec<Option<Runner>>,
    batter: Runner,
}

impl Default for Bases {
    /// A standard three-base diamond.
    fn default() -> Self {
        Bases::new(3)
    }
}

impl Bases {
    /// Empty bases for a field with `count` bases (excluding home).
    pub fn new(count: usize) -> Self {
        Self {
            runners: vec![None; count],
            batter: Runner::AVERAGE,
        }
    }

    /// Number of bases on this field.
    pub fn count(&self) -> usize {
        self.runners.len()
    }

    /// Is the (0-indexed) base occupied? Out-of-range reads are just empty.
    pub fn is_occupied(&self, base: usize) -> bool {
        self.runner(base).is_some()
    }

    /// The runner on the (0-indexed) base, if any.
    pub fn runner(&self, base: usize) -> Option<Runner> {
        self.runners.get(base).copied().flatten()
    }

    /// The speed factor ([`Runner::speed_factor`]) of the runner on `base`,
    /// or of an average runner when it is empty.
    pub fn speed_factor(&self, base: usize) -> f32 {
        self.runner(base).unwrap_or_default().speed_factor()
    }

    /// Sets one base's occupancy, placing a league-average runner — the
    /// scenario/debug seam. Rules move real runners with [`Self::put`] and
    /// [`Self::take`]. Out-of-range writes are ignored.
    pub fn set(&mut self, base: usize, occupied: bool) {
        self.put(base, occupied.then_some(Runner::AVERAGE));
    }

    /// Puts `runner` on `base` (or empties it). Out-of-range writes are
    /// ignored.
    pub fn put(&mut self, base: usize, runner: Option<Runner>) {
        if let Some(slot) = self.runners.get_mut(base) {
            *slot = runner;
        }
    }

    /// Takes the runner off `base`, leaving it empty.
    pub fn take(&mut self, base: usize) -> Option<Runner> {
        self.runners.get_mut(base).and_then(Option::take)
    }

    /// The batter at the plate.
    pub fn batter(&self) -> Runner {
        self.batter
    }

    /// A new batter steps in.
    pub fn set_batter(&mut self, batter: Runner) {
        self.batter = batter;
    }

    /// Empties every base, keeping the base count.
    pub fn clear(&mut self) {
        self.runners.fill(None);
    }

    /// Empties the bases *and* adopts a (possibly different) base count.
    pub fn reset_for(&mut self, count: usize) {
        self.runners.clear();
        self.runners.resize(count, None);
    }
}

/// Batters per roster lineup (regulation nine) — the most an order can hold.
pub const LINEUP_SIZE: u32 = 9;

/// Each team's place in its batting order. The order itself is implicit
/// (slots 1..=size rotate); what the rules require is that it always rotates —
/// every completed plate appearance brings up the next batter. A park with
/// fewer players a side bats fewer ([`BattingOrder::sized`],
/// `FieldSpec::team_size`): the first that many of each roster's lineup.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct BattingOrder {
    home: u32,
    away: u32,
    /// Batters in the order; 0 means a full [`LINEUP_SIZE`].
    size: u32,
}

impl BattingOrder {
    /// A fresh order of `size` batters a side (clamped to 1..=[`LINEUP_SIZE`]).
    pub fn sized(size: u32) -> Self {
        Self {
            size: size.clamp(1, LINEUP_SIZE),
            ..Self::default()
        }
    }

    /// Batters in the order.
    pub fn size(&self) -> u32 {
        if self.size == 0 {
            LINEUP_SIZE
        } else {
            self.size
        }
    }

    /// 1-based lineup slot of the batter currently due up for `team`.
    pub fn current(&self, team: Team) -> u32 {
        let slot = match team {
            Team::Home => self.home,
            Team::Away => self.away,
        };
        slot + 1
    }

    /// The plate appearance ended; the next batter steps in.
    pub fn advance(&mut self, team: Team) {
        let size = self.size();
        let slot = match team {
            Team::Home => &mut self.home,
            Team::Away => &mut self.away,
        };
        *slot = (*slot + 1) % size;
    }

    /// Debug/scenario seam: force `team`'s current (1-based) lineup slot.
    pub fn set_current(&mut self, team: Team, slot: u32) {
        let v = slot.saturating_sub(1) % self.size();
        match team {
            Team::Home => self.home = v,
            Team::Away => self.away = v,
        }
    }
}

/// Flavour of an out. `Fly` carries the tag-up plays it allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutKind {
    Ground,
    Fly {
        /// Deep enough for the runner on second to tag and take third (see
        /// [`TAG_UP_MIN_DIST`]).
        deep: bool,
        /// The runner on third's tag-up race against the throw home (see
        /// [`read_tag_up`]).
        tag: TagUp,
    },
    Pop,
    /// A pop-up caught in foul territory.
    FoulPop,
    /// The runner was hit with the thrown ball (front-yard rules).
    Pegged,
    /// The batter was cut down trying for one base too many; the other
    /// runners keep the `advanced` bases they'd earned.
    Stretching {
        advanced: u32,
    },
}

/// The result of a batted ball.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Outcome {
    Foul,
    Out(OutKind),
    /// The force-and-relay two outs: the runner forced to `out_base`
    /// (0-indexed; `base_count()` = home plate) and the batter at first.
    DoublePlay {
        out_base: usize,
    },
    /// The force got the runner at `out_base` but the batter beat the relay:
    /// one out, batter on first.
    FieldersChoice {
        out_base: usize,
    },
    /// A clean hit worth this many bases (1 = single … up to the base count).
    Hit(u32),
    /// A hit worth `hit` bases on which the lead runner aboard (from 0-indexed
    /// base `runner`) read the play and went for one base more than the hit
    /// gave him — `safe` there, or cut down by the throw (one out). See
    /// [`read_extra_base`].
    ExtraBase {
        hit: u32,
        runner: usize,
        safe: bool,
    },
    HomeRun,
    /// The infielder's throw to first sailed past the bag ([`throw_sails`]):
    /// the batter is safe at first and every runner moves up one — no hit.
    ThrowingError,
}

/// The runner on third's play on a caught fly: no attempt, tagged and
/// scored, or tagged and thrown out at the plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TagUp {
    #[default]
    Hold,
    Scores,
    ThrownOut,
}

/// The batting side's call on a live ball, read at resolution: send the
/// batter for the extra base, hold him a base early, or let the analytic
/// walk decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RunnerCall {
    #[default]
    Neutral,
    Send,
    Hold,
}

/// Every call the batting side has made on a live ball: one for the batter
/// (the held stick: send him for the extra base, hold him a base early)
/// and one for the lead runner aboard (the running-game button sends him
/// for the extra base or home on a tag-up, the manager's-call button holds
/// him; `Neutral` leaves him to his own read). Read at resolution, like
/// [`RunnerCall`] always was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RunnerOrders {
    pub batter: RunnerCall,
    pub lead: RunnerCall,
}

impl From<RunnerCall> for RunnerOrders {
    /// The batter's call alone, the lead runner left to his read.
    fn from(batter: RunnerCall) -> Self {
        RunnerOrders {
            batter,
            lead: RunnerCall::Neutral,
        }
    }
}

/// What a taken ball did to the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum BallCall {
    /// The count advanced.
    Ball,
    /// Ball four — the batter walked, forcing in `runs` runs.
    Walk { runs: u32 },
}

/// What a strike did to the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum StrikeCall {
    /// The count advanced.
    Strike,
    /// Strike three — the batter is out.
    Strikeout,
    /// Strike three got away from the catcher and the batter beat the play
    /// to first: no out, fresh count for the next batter.
    DroppedThird,
}

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
