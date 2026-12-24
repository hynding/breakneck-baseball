//! Pitch kinematics: arsenal selection, ballistic release, the strike zone,
//! and hit-by-pitch.

use bevy::math::{Vec2, Vec3};

use crate::game::ScoreBoard;
use crate::game::roster::{Bats, Throws};
use crate::game::variant::BattingTuning;

use super::{
    Bases, GRAVITY, PITCH_SPEED, ZONE_HALF_WIDTH, ZONE_HIGH, ZONE_LOW, advance_walk,
    aim_to_world_x, mound_reset_pos, reset_count,
};

// ── Pitch & contact kinematics ────────────────────────────────────────────────

/// The pitcher's arsenal. Speeds in m/s; spin in rad/s about world axes for a
/// −Z pitch: +X is backspin (Magnus lift), −X topspin (dive), ±Y sweep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PitchKind {
    Fastball,
    Curveball,
    Changeup,
    /// Hard breaking ball that sweeps to the pitcher's glove side (+X for
    /// the left-hander the numbers are authored for, [`AUTHORED_ARM`]).
    Slider,
    /// Two-seamer that dives and runs to the pitcher's arm side (−X for the
    /// authored left-hander).
    Sinker,
}

/// The arm every number in the arsenal is authored for: the spins, the
/// stick directions that call each pitch, the CPU's locations. The old
/// arsenal (slider sweeping toward +X, sinker running to −X) is a
/// left-hander's: a lefty's glove side is +X. A right-hander throws the
/// exact mirror image (per docs/BASEBALL.md, "Pitching hand").
pub const AUTHORED_ARM: Throws = Throws::Left;

/// `1.0` for the [`AUTHORED_ARM`], `-1.0` for the other: multiply an
/// authored x (aim, spin sweep) by it to get this pitcher's.
pub fn arm_mirror(throws: Throws) -> f32 {
    if throws == AUTHORED_ARM { 1.0 } else { -1.0 }
}

impl PitchKind {
    pub fn speed(self) -> f32 {
        match self {
            PitchKind::Fastball => PITCH_SPEED,
            PitchKind::Curveball => 31.0,
            PitchKind::Changeup => 29.0,
            PitchKind::Slider => 33.0,
            PitchKind::Sinker => 35.0,
        }
    }

    /// What a broadcast radar gun shows for this kind at the nominal pace:
    /// the MLB average release speed (per docs/BASEBALL.md, "Pitch speeds").
    /// The flight itself runs slower ([`Self::speed`], ~20% under MLB on the
    /// heater) so a human can read the pitch; the read-out speaks the
    /// league's language instead, and the order is the league's too — the
    /// in-game changeup is the slowest pitch, but a real one is thrown
    /// harder than a curve. Presentation only: nothing in the rules reads it.
    pub fn broadcast_mph(self) -> f32 {
        match self {
            PitchKind::Fastball => 94.0,
            PitchKind::Sinker => 93.0,
            PitchKind::Slider => 86.0,
            PitchKind::Changeup => 86.0,
            PitchKind::Curveball => 80.0,
        }
    }

    /// This pitch's spin off `throws`'s arm: the authored spin, mirrored
    /// for the other hand (an axial vector across the x = 0 plane keeps its
    /// x and flips y and z), so the sweep and run go the other way.
    pub fn spin_for(self, throws: Throws) -> Vec3 {
        let s = self.spin();
        let m = arm_mirror(throws);
        Vec3::new(s.x, s.y * m, s.z * m)
    }

    /// The pitch a held aim calls for a pitcher throwing `throws`: the
    /// authored directions ([`Self::from_aim`]), mirrored for the other arm,
    /// so the slider is always the pitch aimed toward its own break.
    pub fn called(aim: Vec2, throws: Throws) -> PitchKind {
        PitchKind::from_aim(Vec2::new(aim.x * arm_mirror(throws), aim.y))
    }

    /// [`Self::canonical_aim`] for a pitcher throwing `throws`.
    pub fn canonical_aim_for(self, throws: Throws) -> Vec2 {
        let a = self.canonical_aim();
        Vec2::new(a.x * arm_mirror(throws), a.y)
    }

    /// The authored (left-handed, [`AUTHORED_ARM`]) spin.
    pub fn spin(self) -> Vec3 {
        match self {
            PitchKind::Fastball => Vec3::new(20.0, 0.0, 0.0),
            PitchKind::Curveball => Vec3::new(-18.0, 6.0, 0.0),
            PitchKind::Changeup => Vec3::new(6.0, 0.0, 0.0),
            // −Y spin accelerates a −Z pitch toward +X (the batter's side);
            // +Y sweeps it away toward −X. Mild ±X components add ride/dive.
            PitchKind::Slider => Vec3::new(-4.0, -14.0, 0.0),
            PitchKind::Sinker => Vec3::new(-10.0, 10.0, 0.0),
        }
    }

    /// Held aim at release selects the pitch by its dominant axis: up =
    /// fastball, down = curveball, left = slider, right = sinker, neutral =
    /// changeup. Aim keeps steering location too — aiming high *means*
    /// throwing the heater upstairs, and aiming inside means the sweeper in.
    pub fn from_aim(aim: Vec2) -> PitchKind {
        if aim.x.abs() > PITCH_CALL_AIM && aim.x.abs() >= aim.y.abs() {
            if aim.x < 0.0 {
                PitchKind::Slider
            } else {
                PitchKind::Sinker
            }
        } else if aim.y > PITCH_CALL_AIM {
            PitchKind::Fastball
        } else if aim.y < -PITCH_CALL_AIM {
            PitchKind::Curveball
        } else {
            PitchKind::Changeup
        }
    }

    /// The aim whose [`PitchKind::from_aim`] decode is exactly this pitch —
    /// the scenario library's forced-pitch seam.
    pub fn canonical_aim(self) -> Vec2 {
        match self {
            PitchKind::Fastball => Vec2::new(0.0, 0.6),
            PitchKind::Curveball => Vec2::new(0.0, -0.6),
            PitchKind::Slider => Vec2::new(-0.6, 0.0),
            PitchKind::Sinker => Vec2::new(0.6, 0.0),
            PitchKind::Changeup => Vec2::ZERO,
        }
    }
}

/// How far an aim must lean before it calls a pitch other than the changeup.
pub const PITCH_CALL_AIM: f32 = 0.35;

/// How far a *key* aims a pitch, as a fraction of full stick deflection.
/// Full deflection is deliberately off the plate (the waste pitch, the
/// brush-back), which a stick reaches only by choice. A key has no partial
/// press, so at full deflection every fastball sailed high and every slider
/// hit the batter (play test 2026-12-18: 3 hit batsmen in 3 keyboard
/// sliders). Keys aim just past the pitch-call threshold (0.35) instead,
/// where the CPU aims its own: the fastball is a strike, the curve drops to
/// the knees, and the slider and sinker finish a ball's width off the edges
/// (slider at x ≈ +0.43, short of the batter at 0.52). Measured by
/// `tests/e2e/running_game.rs`; 0.6 still put the slider in his ribs.
pub const KEY_PITCH_AIM: f32 = 0.38;

/// The aim a pitch is thrown with: a stick's aim as held, a key's (or a
/// touch stick's) aim pulled in to [`KEY_PITCH_AIM`] on each axis.
pub fn key_pitch_aim(aim: Vec2, digital: bool) -> Vec2 {
    // An axis counts once it is past the pitch-call threshold: a key always
    // is (1.0, or 0.71 on a diagonal), and a thumb's drift across a touch
    // stick is not, so a drag straight up stays a fastball.
    let snap = |a: f32| {
        if a.abs() > PITCH_CALL_AIM {
            a.signum() * KEY_PITCH_AIM
        } else {
            0.0
        }
    };
    if digital {
        Vec2::new(snap(aim.x), snap(aim.y))
    } else {
        aim
    }
}

/// Where a key's fastball is aimed, as a fraction of full deflection up.
/// At [`KEY_PITCH_AIM`] the ride carried it over the top of the zone: 3 of
/// 3 taken key fastballs were balls in the 2026-12-18 replay. A key calls
/// the pitch; this puts it at the letters, a strike.
pub const KEY_FASTBALL_Y: f32 = 0.12;

/// The pitch a held aim throws: where it is aimed and which pitch it is.
/// A stick's aim is both at once ([`PitchKind::from_aim`]). A key's (or a
/// touch stick's) aim only *calls* the pitch; the location is the measured
/// one for that pitch ([`key_pitch_aim`], [`KEY_FASTBALL_Y`]).
pub fn key_pitch(aim: Vec2, digital: bool, throws: Throws) -> (Vec2, PitchKind) {
    let called = key_pitch_aim(aim, digital);
    let kind = PitchKind::called(called, throws);
    let at = if digital && kind == PitchKind::Fastball {
        Vec2::new(called.x, KEY_FASTBALL_Y)
    } else {
        called
    };
    (at, kind)
}

/// Full-deflection pitch aim in meters of lateral plate target. Named (like
/// its spray sibling below) so an aim-authority retune edits a dial, not a
/// bare literal — the two are coincidentally equal, NOT one convention: this
/// is meters at the plate, [`SPRAY_AIM_FRAC`] is a sine-of-spray fraction.
const PITCH_AIM_X_M: f32 = 0.6;
/// Full-deflection hit-spray pull, as a fraction of the sprayable arc.
const SPRAY_AIM_FRAC: f32 = 0.6;

/// Solves the ballistic release velocity for a pitch of `kind` from
/// `pitch_distance` aimed at plate location `(aim.x, aim.y)` (both in
/// −1.0..=1.0, zero = middle of the zone). Deliberately gravity-only: the
/// kind's spin then bends the flight (fastballs ride, curveballs dive), so a
/// pitch's character *is* its physics. `pitch_speed_scale`
/// (`PaceTuning::pitch_speed_scale`) scales `kind.speed()` at release — the
/// one dial that speeds up or slows down every pitch in the arsenal — before
/// the ballistic solve, so the scaled flight time keeps the aim accurate at
/// any scale, not just 1.0.
pub fn pitch_velocity_kind(
    kind: PitchKind,
    aim: Vec2,
    pitch_distance: f32,
    pitch_speed_scale: f32,
) -> Vec3 {
    // Wide enough that a full-inside aim reaches the batter's body — painting
    // the inside corner risks a hit-by-pitch. Negated: stick-right means
    // screen-right, which the behind-home camera renders as world −X.
    let target_x = aim_to_world_x(aim.x) * PITCH_AIM_X_M;
    // Centred on the *current* zone's middle (so "zero = middle of the
    // zone" stays true whatever the rulebook heights are); ±0.45 spans the
    // zone edge to just outside it — full-up still paints above the
    // letters, full-down still bounces the curve in the dirt.
    let target_y = (ZONE_LOW + ZONE_HIGH) / 2.0 + aim.y * 0.45;
    let speed = kind.speed() * pitch_speed_scale;

    let start = mound_reset_pos(pitch_distance);
    let flight = pitch_distance / speed;
    let vx = (target_x - start.x) / flight;
    let vy = (target_y - start.y) / flight + 0.5 * GRAVITY * flight;

    Vec3::new(vx, vy, -speed)
}

/// Spin imparted by the bat: sidespin toward the spray side plus mild
/// backspin (−X lifts a +Z batted ball). Single source of truth — the live
/// ball and the landing predictor both use it.
pub fn hit_spin(vel: Vec3) -> Vec3 {
    Vec3::new(-6.0, vel.x.signum() * vel.length() * 0.25, 0.0)
}

/// Exit speed (m/s) of a dead-on swing before the quality multiplier — the
/// top of the contact continuum. With `exit_perfect` 1.28 on top this is a
/// ~100 mph barrel; with `exit_solid` 0.95 at the Solid edge it is a ~60 mph
/// blooper. `tests/balance_sim.rs` arbitrates this number, not feel.
const EXIT_PEAK: f32 = 31.0;
/// How much of [`EXIT_PEAK`] a swing at the very edge of the foul window has
/// lost (0.36 → a 130 ms-late swing still leaves the bat at 64% of peak).
/// Linear in the timing error so Solid contact is a real *continuum* from
/// blooper to liner instead of one fixed dribbler: the old model graded
/// power by the ball's distance from a fixed point in *metres*, which at
/// pitch speed bottomed out inside ~30 ms — every Solid swing left the bat
/// at the same 39 mph.
const EXIT_FALLOFF: f32 = 0.36;
/// Degrees of launch tilt at one Solid-window of timing error: an early
/// swing gets under the ball (pop-up), a late one tops it (grounder). The
/// tilt grows with the *square* of the error, so Perfect contact keeps its
/// aimed launch while Solid-edge contact is pushed to the extremes — the
/// shape of real mishits (Statcast: soft contact is pop-ups and grounders,
/// not 60 mph bloopers at a base-hit angle, which is where a linear tilt
/// parked every Solid swing and ran up a .450 BABIP in the 2026-10 study).
const TIMING_LAUNCH_DEG: f32 = 30.0;
/// Launch angle (degrees) past which a swing is getting *under* the ball:
/// every degree above it costs [`LOFT_FADE_PER_DEG`] of exit speed. Real
/// carry peaks in the high 20s and falls off above it; this game's light
/// drag kept a 40° uppercut carrying further than a 30° barrel, so a human
/// living at full stick-up plus an early tilt hit 510–525 ft moonshots on
/// every Perfect swing (per docs/BASEBALL.md, "Home run distance": nobody hit
/// one 480 ft in 2024). Above the CPU's 28.8° launch-aim ceiling, so the
/// CPU's home-run economy only feels it on early-tilted contact.
const LOFT_FADE_START_DEG: f32 = 32.0;
/// Fraction of exit speed lost per degree of launch above
/// [`LOFT_FADE_START_DEG`].
const LOFT_FADE_PER_DEG: f32 = 0.01;

/// Converts swing timing + aim into a batted-ball velocity.
///
/// Timing is everything: `dt_ms` is the signed swing error at the bat
/// (`flow::swing_dt_ms`, early = negative). Dead-on is the hardest contact;
/// exit speed falls linearly with |dt| across the foul window
/// ([`EXIT_PEAK`], [`EXIT_FALLOFF`]), and the launch tilts up when early and
/// down when late ([`TIMING_LAUNCH_DEG`]), and loft past
/// [`LOFT_FADE_START_DEG`] costs speed — a mistimed swing still produces a
/// catchable ball, keeping the out rate and inning pace in line with arcade
/// baseball. Graded in milliseconds, never metres, so the feel is the same
/// off a changeup and a heater. The pull-side yaw of mistimed contact is
/// [`apply_contact_quality`]'s, not this function's.
pub fn hit_velocity(dt_ms: f32, aim: Vec2, batting: &BattingTuning) -> Vec3 {
    let miss = (dt_ms.abs() / batting.foul_ms.max(f32::EPSILON)).clamp(0.0, 1.0);
    let speed = EXIT_PEAK * (1.0 - EXIT_FALLOFF * miss);
    // Early (negative) timing tilts the launch up, late tilts it down, by
    // up to 1.5 Solid-windows' worth so the foul-window fringe keeps tilting.
    let err = (dt_ms / batting.solid_ms.max(f32::EPSILON)).clamp(-1.5, 1.5);
    let tilt = -err.signum() * err * err * TIMING_LAUNCH_DEG;
    // Aim sets the intended launch: stick-down (aim.y = −1) is a −4° chopper,
    // neutral a 14° line drive — the base hit angle — and stick-up a 32° fly;
    // aiming up trades hittability for home-run power. Spray is negated so stick-right pulls toward
    // screen-right (world −X).
    let launch_deg = (-4.0 + 36.0 * (aim.y * 0.5 + 0.5) + tilt).clamp(-8.0, 72.0);
    let launch = launch_deg.to_radians();
    let speed = speed * (1.0 - LOFT_FADE_PER_DEG * (launch_deg - LOFT_FADE_START_DEG).max(0.0));
    let spray = (aim_to_world_x(aim.x) * SPRAY_AIM_FRAC).clamp(-0.95, 0.95);

    let horizontal = speed * launch.cos();
    Vec3::new(
        horizontal * spray.sin(),
        speed * launch.sin(),
        horizontal * spray.cos(),
    )
}

/// Is a plate-crossing point (x = horizontal, y = height) a called strike?
pub fn is_in_zone(crossing: Vec2) -> bool {
    crossing.x.abs() <= ZONE_HALF_WIDTH && crossing.y >= ZONE_LOW && crossing.y <= ZONE_HIGH
}

/// Inner edge of the batter's body window; a right-handed batter stands at
/// x ≈ +0.7 (see `game::player`), a lefty at x ≈ −0.7.
const BATTER_X_MIN: f32 = 0.52;
/// Above this the pitch sails over the batter's head.
const BATTER_Y_MAX: f32 = 1.7;

/// Does a plate-crossing point plunk the batter? Only meaningful on a take —
/// swinging at the pitch negates a hit-by-pitch, as in the rulebook. `bats`
/// says which side of the plate he is standing on.
pub fn hits_batter(crossing: Vec2, bats: Bats) -> bool {
    crossing.x * bats.mirror() >= BATTER_X_MIN && crossing.y > 0.0 && crossing.y <= BATTER_Y_MAX
}

/// Awards first base after a hit-by-pitch: dead ball, forced runners only.
/// Returns runs forced in.
#[must_use]
pub fn hit_by_pitch(score: &mut ScoreBoard, bases: &mut Bases) -> u32 {
    let runs = advance_walk(bases);
    score.add_runs(runs);
    reset_count(score);
    runs
}

// ── Wild pitches ──────────────────────────────────────────────────────────────

/// A pitch crossing the plate this low has bounced in the dirt in front of
/// it: the catcher can't smother it and it skips to the backstop.
pub const WILD_PITCH_LOW_M: f32 = 0.175;
/// A pitch crossing this far to either side of the plate's centre is past
/// the catcher's reach.
pub const WILD_PITCH_WIDE_M: f32 = 0.70;

/// Does a pitch that crossed at `crossing` get by the catcher? Keyed off
/// the crossing alone, like every other call on a pitch — no dice. The two
/// edges sit in the thin tails of the CPU's pitch spread: in the realism
/// harness (48 team-games, 2,327 pitches with runners on) they let 16 get
/// by, 0.33 per team-game against MLB's 0.29 wild pitches plus a few passed
/// balls (per docs/BASEBALL.md, "Wild pitches and passed balls").
pub fn gets_by_catcher(crossing: Vec2) -> bool {
    crossing.y < WILD_PITCH_LOW_M || crossing.x.abs() > WILD_PITCH_WIDE_M
}

/// Does a swinging strike three get away from the catcher so the batter can
/// run? Only a pitch in the dirt — the same floor [`gets_by_catcher`] uses —
/// can't be held, and the batter may run only with first base open (Official
/// Baseball Rules 5.05(a)(2); the rule's two-out case, which would force the
/// runners, is not modeled). Per docs/BASEBALL.md ("Dropped third strike").
pub fn drops_third_strike(crossing: Vec2, first_occupied: bool) -> bool {
    crossing.y < WILD_PITCH_LOW_M && !first_occupied
}

/// A pitch got by the catcher with the ball live: every runner moves up a
/// base (the man on third scores). The batter's count is untouched — the
/// pitch was already called. Returns runs scored.
#[must_use]
pub fn wild_pitch(score: &mut ScoreBoard, bases: &mut Bases) -> u32 {
    let runs = super::advance::advance_runners_only(bases, 1);
    score.add_runs(runs);
    runs
}

// ── Bunts ─────────────────────────────────────────────────────────────────────

/// How far off the plate's centre a squared-around batter can still get
/// the bat on a pitch.
pub const BUNT_REACH_X: f32 = 0.45;
/// How far above the zone's top and below its bottom he can still reach it.
pub const BUNT_REACH_Y: f32 = 0.12;
/// A bunt's speed off the deadened bat (m/s): about 20 mph, enough to roll
/// past the plate and die short of the infielders' depth.
pub const BUNT_SPEED: f32 = 6.5;
/// How far off straightaway a bunt is pushed toward a line (radians, ~25°).
pub const BUNT_ANGLE: f32 = 0.44;

/// Can a batter squared around to bunt get the bat on a pitch crossing at
/// `crossing`? A strike or near it; anything wilder he pulls back from.
pub fn bunt_reaches(crossing: Vec2) -> bool {
    crossing.x.abs() <= BUNT_REACH_X
        && crossing.y >= ZONE_LOW - BUNT_REACH_Y
        && crossing.y <= ZONE_HIGH + BUNT_REACH_Y
}

/// The bunt's launch velocity: deadened, angled down into the grass, and
/// pushed toward the third-base line — or toward first when the batter
/// held the stick to the right (`aim_x`, screen-right = world −X, first
/// base's side).
pub fn bunt_velocity(aim_x: f32) -> Vec3 {
    let yaw = if aim_x > 0.3 { -BUNT_ANGLE } else { BUNT_ANGLE };
    Vec3::new(yaw.sin(), -0.12, yaw.cos()).normalize() * BUNT_SPEED
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "pitch.test.rs"]
mod tests;
