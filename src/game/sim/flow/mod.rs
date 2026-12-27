//! Game flow — the real-time at-bat/play state machine.
//!
//! Within [`GameState::Playing`] the game cycles through a small [`Phase`]
//! machine for each pitch:
//!
//! ```text
//! PrePitch --release--> Pitch --contact--> InPlay --resolved--> Result --> PrePitch
//!                          \--take/miss--> (count) --> Result --> PrePitch
//! ```
//!
//! All baseball *rules* (base running, the count, game-over, the live-play
//! races) live in [`crate::game::rules`] as pure, unit-tested functions; this
//! module reads input, drives the phases and timers, and translates rule
//! results into banners and state transitions. Contact settles only what
//! physics settles (a ball over the fence — see [`rules::classify_contact`]);
//! everything else stays **live**: the fielding simulation reports what
//! happens on the grass ([`LiveBallEvent`]) and [`resolve_live_play`] turns
//! those reports into the call via kinematic runner-vs-throw races.
//!
//! The phase machine is split by where each phase's work happens: [`pitch`]
//! owns everything up to and including the swing/take judgment (PrePitch,
//! WindUp, Pitch), [`live`] owns the live-ball chase once contact puts a ball
//! in play (InPlay), and [`result`] owns the result pause and the shared
//! rule-result → banner translation. This module keeps the shared state
//! ([`Play`], [`Phase`], the events) and the plugin wiring.

use bevy::prelude::*;

use crate::game::ai::{
    CpuConfig, CpuState, apply_difficulty, cpu_defense, cpu_offense, reset_cpu_clock,
    tick_cpu_clock,
};
use crate::game::highlight::{BestPlay, PlayFacts};
use crate::game::mojo::{Mojo, PaResult};
use crate::game::roster::{AtBat, OnMound};
use crate::game::rules::{self, Bases, BattingOrder, Outcome};
use crate::game::variant::Ruleset;
use crate::game::{GameState, Team};

mod basepaths;
mod bullpen;
mod live;
mod pitch;
mod result;
mod umpire;

pub(crate) use pitch::late_swing_z;
pub use pitch::{SWING_CONTACT_SECS, bat_arrival_z, swing_dt_at_contact_ms};

// ── Tuning constants ──────────────────────────────────────────────────────────

/// Seconds the result banner lingers before the next pitch. Live gameplay
/// reads this off `Ruleset.pace.result_secs`; `Play::default()` keeps this
/// const as its bootstrap value (no resource access at construction), and
/// it's `PaceTuning::default()`'s source of truth.
pub(crate) const RESULT_SECS: f32 = 1.2;
/// Per-outcome result pauses (TODO 101), sized off the reference footage
/// (docs/agent/SMB3-REFERENCE-NOTES.md §2.3–2.6): a ball is the quietest
/// event in the game; a strike holds just long enough for the batter's
/// follow-through and the call text; a foul and a strikeout hold longer.
/// Each is the hold *before* the curtain — beats that dip to black
/// ([`ResultBeat::dips`]) add [`CURTAIN_SECS`] on top. Live gameplay reads
/// these off `Ruleset.pace` (`PaceTuning::result_secs_for`).
pub(crate) const BALL_RESULT_SECS: f32 = 0.8;
pub(crate) const STRIKE_RESULT_SECS: f32 = 0.8;
pub(crate) const FOUL_RESULT_SECS: f32 = 1.4;
pub(crate) const STRIKEOUT_RESULT_SECS: f32 = 2.2;
/// A walk, a hit-by-pitch, or a dropped third strike: the plate appearance
/// ends and the batter takes his base before the next one steps in.
pub(crate) const WALK_RESULT_SECS: f32 = 1.4;
/// How long the walk-up holds between plate appearances before it dismisses
/// itself (TODO 103): the incoming batter's card and a close plate shot,
/// where the reference footage spends its seconds. A batting-side action
/// press ends it sooner; the CPU never presses, so its at-bats take the
/// full hold. Live gameplay reads `Ruleset.pace.walkup_secs`.
pub(crate) const WALKUP_SECS: f32 = 3.0;
/// How long the curtain takes to close at the end of a result pause that
/// dips to black — the beat's punctuation, and the cover under which the
/// mound reset happens unseen. The pause's phase flip waits for it.
pub const CURTAIN_SECS: f32 = 0.2;
/// How long the themed wipe takes to sweep in at the end of a beat that
/// ended the plate appearance — the reference's logo wipe before the next
/// batter's walk-up, slower than the dip so it reads as a panel, not a cut.
pub const WIPE_SECS: f32 = 0.5;
/// Minimum seconds between pickoff throws — the arm has to reload, so a held
/// button can't machine-gun the bag. Live gameplay reads this off
/// `Ruleset.pace.pickoff_cooldown_secs`; this const only remains as
/// `PaceTuning::default()`'s source of truth.
pub(crate) const PICKOFF_COOLDOWN_SECS: f32 = 0.9;

// ── Phase state ───────────────────────────────────────────────────────────────

/// The current step of an at-bat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    /// Waiting for the defense to throw a pitch.
    #[default]
    PrePitch,
    /// The pitcher's delivery is playing out; the ball hasn't left the hand.
    WindUp,
    /// Ball is travelling to the plate; the batter may swing.
    Pitch,
    /// The ball has been hit and is live.
    InPlay,
    /// A short pause showing the result before the next pitch.
    Result,
}

impl Phase {
    /// The pre-contact "duel window" — batter and pitcher squared off, the
    /// ball not yet in play. The one home for a predicate that was spelled
    /// inline in eight places (runner dueling, rig behavior, the zone box
    /// and PCI reticle, banners, the touch pad's claim window) — a new
    /// phase or a redefined window edits here, PLUS one deliberate inline
    /// sibling: `camera::framing::duel_framing_wanted` matches every
    /// `Phase` exhaustively (a guard arm would forfeit the compile error a
    /// new phase must trigger there), so a window change edits its first
    /// arm by hand.
    pub fn pre_contact(self) -> bool {
        matches!(self, Phase::PrePitch | Phase::WindUp | Phase::Pitch)
    }

    /// The delivery window — the pitcher has committed (wind-up under way
    /// or the ball in flight). [`Self::pre_contact`]'s sibling, named for
    /// the same reason: the touch translator's tap-swing claim and the
    /// rig's stance window must stay the same window, and an inline
    /// `WindUp | Pitch` in each file could drift.
    pub fn in_delivery(self) -> bool {
        matches!(self, Phase::WindUp | Phase::Pitch)
    }
}

/// What kind of result the current pause is showing — the key into
/// `PaceTuning::result_secs_for` and the answer to whether the beat ends
/// with a dip to black. Flow sets it as it ends the pitch or play; the
/// presentation reads it (`Play::result_beat`) and never guesses from the
/// banner text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultBeat {
    /// A taken ball: no big text, no dip — straight back to the duel.
    Ball,
    /// A called or swinging strike (not the third).
    Strike,
    /// A foul ball or foul tip.
    Foul,
    /// Strike three into the mitt.
    Strikeout,
    /// The batter takes his base on a dead ball: ball four, a plunking, or
    /// a dropped third strike he ran out.
    Walk,
    /// A pickoff out at the bag.
    Pickoff,
    /// A batted ball's call (out, hit, home run) — the live-play pause.
    InPlay,
}

impl ResultBeat {
    /// Whether the pause ends with the curtain closing: every beat except a
    /// taken ball, per the reference footage.
    pub fn dips(self) -> bool {
        !matches!(self, ResultBeat::Ball)
    }

    /// How long this beat's curtain takes to close: the themed wipe for a
    /// beat that ended the plate appearance, the quick dip otherwise.
    pub fn curtain_secs(self) -> f32 {
        if self.ends_plate_appearance() {
            WIPE_SECS
        } else {
            CURTAIN_SECS
        }
    }

    /// Whether this beat ended the plate appearance — the next batter walks
    /// up before the next pitch. A pickoff and a foul leave the same batter
    /// in the box; a taken ball or a strike keeps the count alive.
    pub fn ends_plate_appearance(self) -> bool {
        matches!(
            self,
            ResultBeat::Strikeout | ResultBeat::Walk | ResultBeat::InPlay
        )
    }

    /// The beat a judged strike lands in.
    pub(super) fn for_strike(call: rules::StrikeCall) -> Self {
        match call {
            rules::StrikeCall::Strike => ResultBeat::Strike,
            rules::StrikeCall::Strikeout => ResultBeat::Strikeout,
            rules::StrikeCall::DroppedThird => ResultBeat::Walk,
        }
    }
}

/// Runtime state for the play machine.
///
/// The three clusters below have different lifetimes — the pitch in flight,
/// the pre-pitch duel, and the batted ball — and each is reset at a different
/// moment. Grouping them means a new field lands in exactly one of them, and
/// a reader can see at a glance which phase owns it.
#[derive(Resource)]
pub struct Play {
    pub phase: Phase,
    timer: Timer,
    resolved: bool,
    /// Which beat the current result pause is (set as the pitch/play ends,
    /// cleared at the PrePitch reset).
    beat: Option<ResultBeat>,
    /// The curtain closing at the end of a dipping result pause (or of the
    /// walk-up): started once the pause timer and the runners are done, and
    /// the phase flips only when it finishes, so the reset lands on a black
    /// screen.
    curtain: Option<Timer>,
    /// The walk-up hold at the start of a plate appearance: while `Some`,
    /// the ball is held (no steal window, no pitch) and the incoming batter
    /// is introduced. Ends on the batting side's action or when it expires,
    /// through the curtain.
    walkup: Option<Timer>,
    /// The pitch in flight, and how the catcher received it.
    pitch: PitchState,
    /// The pre-pitch leadoff / pickoff duel.
    duel: DuelState,
    /// The batted ball, from contact to the announced call.
    live: LiveState,
    /// The home side just won it in its last at-bat ([`watch_walk_off`]):
    /// held until the game ends, so the celebration plays out.
    walk_off: bool,
}

#[derive(Default)]
struct PitchState {
    /// Plate-crossing point (x, y), recorded once as the pitch passes the plate.
    crossing: Option<Vec2>,
    /// Aim + selected kind stored at windup start, released as the pitch when
    /// the delivery ends.
    pending: Option<(Vec2, rules::PitchKind)>,
    /// The kind of the pitch currently in flight (set at release). Drives the
    /// steal resolution and the radar-gun read-out.
    kind: Option<rules::PitchKind>,
    /// The fraction of release speed the pitch in flight lost to the
    /// pitcher's fatigue ([`crate::game::fatigue::velocity_scale`]); 0 for a
    /// fresh arm.
    speed_fade: f32,
    /// A swing the batter has committed to but whose bat hasn't come
    /// through the zone yet: the press starts the swing, and the judgement
    /// waits [`pitch::SWING_CONTACT_SECS`] for the bat to arrive — so the
    /// swing is *seen* before the ball leaves it (or misses it).
    swing: Option<pitch::PendingSwing>,
    /// The bat came through and missed (the judged timing error, ms): the
    /// strike is called only once the ball has crossed the plate into the
    /// mitt — the same trigger a take is judged on — so the miss is seen
    /// before it is announced.
    whiff: Option<f32>,
    /// The last pitch ended untouched (take / swing-through): the ball is on
    /// its way to the catcher's mitt, and [`catcher_receives`] may stop it.
    taken: bool,
    /// A pitch reached the catcher's glove before the take/swing was
    /// logically judged (the timing window can stay open well past the
    /// catcher now — see `late_swing_z`) and was hidden there for
    /// presentation, ahead of the official freeze. Cleared whenever the ball
    /// turns out *not* to be caught after all (a legitimately late hit, a
    /// dropped third, HBP) so it can't linger invisible.
    presentational_catch: bool,
    /// The catcher received this at-bat's last pitch in the mitt (either
    /// the presentational glove-hide or the official freeze) — the camera
    /// holds the tight at-bat framing through the result pause instead of
    /// zooming out. Never set by dirt balls, sailed pitches, HBP, or
    /// anything hit; cleared at the PrePitch reset.
    gloved: bool,
    /// The umpire's call on this play's last judged strike (take or swing),
    /// held through the result pause, cleared at the PrePitch reset. The
    /// read-only seam observers use to recognize a dropped third without
    /// string-matching the banner (the Coach — TODO 59).
    last_strike_call: Option<rules::StrikeCall>,
    /// The pitch got by the catcher for a wild pitch: it plays to the
    /// backstop, never the mitt. Cleared at the PrePitch reset.
    got_away: bool,
}

struct DuelState {
    /// The batting side sent the lead runner as the delivery started
    /// (aim held down through the windup).
    armed: bool,
    /// Last wind-up frame's send read, for the two-frame confirm in
    /// `wind_up`: a SEND is a *held* gesture ("hold Down through the
    /// windup"), and latching off a single frame let a touch tap's
    /// one-frame position aim (a low swing tap) send a runner nobody
    /// called.
    send_prev: bool,
    /// How far into the wind-up the runner broke (0 = on first movement,
    /// or already going from a stretched lead) — the jump half of the steal
    /// race (`rules::steal_race`).
    break_fraction: f32,
    /// The lead the runner broke from, snapshotted at release — the other
    /// half of his jump. Only a lead stretched during the window (while the
    /// pickoff threat was live) is longer than normal.
    jump_lead_m: f32,
    /// The catcher's arm (`Ratings::arm_factor`, 1.0 average), snapshotted
    /// at release — the defense's half of the steal race.
    catcher_arm: f32,
    /// No fielder squats behind the plate (the yard): nothing gets *by* a
    /// catcher and no strike three is dropped — the pitch is simply dead
    /// against the fence. Snapshotted at release.
    no_catcher: bool,
    /// The pre-pitch steal window: while running, the pitch is gated and the
    /// leadoff/pickoff duel is live. Zero-length when nobody can steal.
    hold: Timer,
    /// Reload time between pickoff throws.
    pickoff_cooldown: Timer,
    /// A pitch press that landed while the window still held the ball: it
    /// is thrown the moment the window closes instead of being swallowed
    /// (the pickoff lives on its own button now, so a press here only ever
    /// means "pitch").
    pitch_queued: bool,
    /// The aim held when that press was queued. The press is the commit:
    /// a tap of aim + action during the window used to be thrown, once the
    /// window closed, with whatever was held *then* (usually nothing), so
    /// every pitch with a runner on came out a changeup down the middle
    /// (play test 2026-12-18).
    queued_aim: Option<(Vec2, rules::PitchKind)>,
    /// A throw at a bag in the running game — a pickoff, or the catcher's
    /// throw on a steal — staged from release to tag.
    throw: Option<DuelThrow>,
    /// The batter has squared around to bunt this pitch, holding the stick
    /// this way (`aim.x`; right pushes it toward first). Set and cleared
    /// with the manager's-call button, and wiped when the pitch ends.
    bunt: Option<f32>,
}

/// Which running-game throw is in the air.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuelThrowKind {
    /// The pitcher throws over to the runner's own bag.
    Pickoff,
    /// The catcher throws to the bag the runner is stealing.
    Steal,
}

/// A running-game throw, *decided* as it starts (the pure race in
/// `rules::pickoff_beats_runner` / `rules::steal_would_succeed`) and
/// *called* — the rules applied, the banner raised — when it lands, so the
/// runner's dive or slide and the ball's flight are seen before the call.
#[derive(Clone, Debug)]
struct DuelThrow {
    kind: DuelThrowKind,
    /// The runner's bag when the throw started (0-indexed).
    runner: usize,
    timing: rules::ThrowTiming,
    /// Release → tag.
    clock: Timer,
    /// The runner beats the throw.
    safe: bool,
    /// The tag has landed and the call is made.
    landed: bool,
    /// After the tag: how long the shot holds on the bag before the duel
    /// resumes (pickoffs only — a steal holds through its result pause).
    linger: Timer,
}

/// Seconds a safe pickoff holds the base shot after the tag before the duel
/// resumes.
const PICKOFF_LINGER_SECS: f32 = 1.0;

impl DuelThrow {
    fn new(kind: DuelThrowKind, runner: usize, timing: rules::ThrowTiming, safe: bool) -> Self {
        Self {
            kind,
            runner,
            timing,
            clock: Timer::from_seconds(timing.total_secs(), TimerMode::Once),
            safe,
            landed: false,
            linger: Timer::from_seconds(PICKOFF_LINGER_SECS, TimerMode::Once),
        }
    }

    /// The bag the throw goes to.
    fn target(&self) -> usize {
        match self.kind {
            DuelThrowKind::Pickoff => self.runner,
            DuelThrowKind::Steal => self.runner + 1,
        }
    }
}

/// A read-only view of the running-game throw for presentation and the
/// rigs: who throws where, how far along it is, and how it comes out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuelThrowView {
    pub kind: DuelThrowKind,
    /// The runner's bag when the throw started (0-indexed).
    pub runner: usize,
    /// The bag the ball is thrown to (0-indexed).
    pub target: usize,
    /// Seconds since the throw started (the spin move / exchange first).
    pub elapsed_secs: f32,
    pub timing: rules::ThrowTiming,
    /// The runner beats the throw (decided at the start).
    pub safe: bool,
    /// The tag has landed and the call is made.
    pub landed: bool,
}

impl DuelThrowView {
    /// Seconds until the ball reaches the bag (0 once it has).
    pub fn remaining_secs(&self) -> f32 {
        (self.timing.total_secs() - self.elapsed_secs).max(0.0)
    }

    /// The ball's progress along its flight, 0 at release to 1 at the bag
    /// (0 through the spin move / exchange).
    pub fn flight_fraction(&self) -> f32 {
        ((self.elapsed_secs - self.timing.release_secs) / self.timing.flight_secs.max(1e-3))
            .clamp(0.0, 1.0)
    }

    /// Whether the ball has left the thrower's hand.
    pub fn released(&self) -> bool {
        self.elapsed_secs >= self.timing.release_secs
    }
}

impl Default for DuelState {
    fn default() -> Self {
        Self {
            armed: false,
            send_prev: false,
            break_fraction: 0.0,
            jump_lead_m: rules::LEAD_NORMAL_M,
            catcher_arm: 1.0,
            no_catcher: false,
            // Zero-length until `steal_window_for` sizes it at the reset.
            hold: Timer::from_seconds(0.0, TimerMode::Once),
            pickoff_cooldown: Timer::from_seconds(0.0, TimerMode::Once),
            pitch_queued: false,
            queued_aim: None,
            throw: None,
            bunt: None,
        }
    }
}

#[derive(Default)]
struct LiveState {
    /// A call decided by the throw race but not yet announced: the ball is
    /// still in the air, and the play stays visually alive (the throw flies,
    /// the batter rounds the bases) until fielding reports it settled.
    pending_call: Option<Outcome>,
    /// The ball in play was bunted: a ground out that moves runners up is a
    /// sacrifice, and a foul with two strikes is strike three.
    bunted: bool,
    /// `Time::elapsed_secs` at contact — the live-play race clock's zero.
    contact_at: f32,
    /// A wall carom has already been called this play (one banner per play).
    wall_called: bool,
    /// The quality of the most recent judged swing this at-bat (any swing,
    /// whiff included), stashed for presentation — the HR fireworks scale up
    /// off a dead-on Perfect. Cleared at reset (per at-bat).
    last_contact_quality: Option<rules::ContactQuality>,
    /// This play is a home run: set at contact, held through the trot and the
    /// result pause (so the camera can orbit the trot), cleared at reset.
    home_run: bool,
    /// The batted ball's announced call, held through the result pause so
    /// presentation can stage it (the umpire's signal at the bag); cleared
    /// at reset.
    last_outcome: Option<Outcome>,
    /// The batting side's calls on this live ball, refreshed every frame
    /// until the play is called ([`live::latch_runner_orders`]) and read at
    /// resolution by both the umpire and the fielder deciding his throw.
    orders: rules::RunnerOrders,
    /// The runners on the basepaths, when a player is fielding or running by
    /// hand ([`basepaths`]): opened at contact, kept through the result
    /// pause for the rigs, dropped at reset (or when the ball lands foul).
    run: Option<rules::LiveRun>,
    /// The lead-runner call a human offense pressed this play (the
    /// running-game button sends, the manager's call holds); `None` until a
    /// press. Cleared at contact.
    lead_choice: Option<rules::RunnerCall>,
}

impl Play {
    /// Whether the current play's call has already been made (home runs at
    /// contact; live balls once [`resolve_live_play`] rules). The camera uses
    /// this to pick between play-framing and trot-following shots.
    pub fn is_resolved(&self) -> bool {
        self.resolved
    }

    /// Seconds since contact, given the current `Time::elapsed_secs` — the
    /// live-play race clock the fielding choreography and rules share.
    pub fn since_contact(&self, now: f32) -> f32 {
        now - self.live.contact_at
    }

    /// Whether the batting side sent the runners with the windup (the
    /// hit-and-run jump); read by the throw races.
    pub fn runners_going(&self) -> bool {
        self.duel.armed
    }

    /// The batting side's calls on the live ball — the batter's and the
    /// lead runner's ([`rules::RunnerOrders`]) — as of this frame.
    pub fn runner_orders(&self) -> rules::RunnerOrders {
        self.live.orders
    }

    /// The runners of a live play run by hand, if this is one
    /// ([`rules::LiveRun`]).
    pub fn live_run(&self) -> Option<&rules::LiveRun> {
        self.live.run.as_ref()
    }

    /// Whether the pre-pitch steal window is still open: the pitch is held,
    /// leads may stretch, and a defensive action is a pickoff throw.
    /// How far through the wind-up the delivery is (0..1), while winding
    /// up — when a send goes decides the runner's jump.
    pub fn windup_fraction(&self) -> Option<f32> {
        (self.phase == Phase::WindUp).then(|| self.timer.fraction())
    }

    pub fn in_steal_window(&self) -> bool {
        !self.duel.hold.is_finished()
    }

    /// The running-game throw being staged — a pickoff during the duel, or
    /// the catcher's throw on a steal during the result pause — if any.
    pub fn duel_throw(&self) -> Option<DuelThrowView> {
        self.duel.throw.as_ref().map(|t| DuelThrowView {
            kind: t.kind,
            runner: t.runner,
            target: t.target(),
            elapsed_secs: t.clock.elapsed_secs(),
            timing: t.timing,
            safe: t.safe,
            landed: t.landed,
        })
    }

    /// Whether a pitch press is waiting for the steal window to close.
    pub fn pitch_queued(&self) -> bool {
        self.duel.pitch_queued
    }

    /// The hit the umpire has already decided but not yet announced (the
    /// throw is still in the air): `Some((bases, extra))` lets the runner
    /// rigs break for the bases they've earned while the play finishes —
    /// `extra` names the runner (by origin base) going for one more, and
    /// whether he makes it.
    pub fn pending_hit(&self) -> Option<(u32, Option<(usize, bool)>)> {
        match self.live.pending_call {
            Some(Outcome::Hit(n)) => Some((n, None)),
            // A throw sailing past first: everyone runs one base, as on a single.
            Some(Outcome::ThrowingError) => Some((1, None)),
            Some(Outcome::ExtraBase { hit, runner, safe }) => Some((hit, Some((runner, safe)))),
            _ => None,
        }
    }

    /// Whether the decided-but-unannounced call is a caught fly with the
    /// runner on third tagging: he breaks for the plate on the throw.
    pub fn pending_tag_up(&self) -> bool {
        matches!(
            self.live.pending_call,
            Some(Outcome::Out(rules::OutKind::Fly {
                tag: rules::TagUp::Scores | rules::TagUp::ThrownOut,
                ..
            }))
        )
    }

    /// The most recent judged swing's quality this at-bat (any swing), or
    /// `None` before the first swing. Read by the home-run fireworks.
    pub fn last_contact_quality(&self) -> Option<rules::ContactQuality> {
        self.live.last_contact_quality
    }

    /// The hit/out already decided but not yet announced (the throw is still
    /// in the air), for debug readouts.
    pub fn pending_call(&self) -> Option<Outcome> {
        self.live.pending_call
    }

    /// Seconds left in the pre-pitch steal window, for debug readouts.
    pub fn steal_window_remaining(&self) -> f32 {
        self.duel.hold.remaining_secs()
    }

    /// Whether the live/just-finished play is a home run — held from contact
    /// through the trot and the result pause so the camera can orbit it.
    pub fn is_home_run(&self) -> bool {
        self.live.home_run
    }

    /// Whether the home side has just won the game in its last at-bat — the
    /// walk-off, celebrated (banner, fireworks, the orbit shot) until the
    /// game ends.
    pub fn is_walk_off(&self) -> bool {
        self.walk_off
    }

    /// Whether the catcher gloved this at-bat's last pitch — read by the
    /// camera to hold the at-bat framing through the result pause.
    pub fn pitch_gloved(&self) -> bool {
        self.pitch.gloved
    }

    /// Where this play's pitch crossed the plate (`None` before it gets
    /// there; cleared at the next PrePitch) — the point every call on it is
    /// judged from.
    pub fn pitch_crossing(&self) -> Option<Vec2> {
        self.pitch.crossing
    }

    /// Whether this play's pitch got by the catcher — a wild pitch, which
    /// legitimately never reaches the mitt (the Coach's exemption).
    pub fn pitch_got_away(&self) -> bool {
        self.pitch.got_away
    }

    /// The call on this play's last judged strike (`None` before one lands;
    /// cleared at the next PrePitch). Observers read this for the decision
    /// itself — notably `StrikeCall::DroppedThird`, whose untouched pitch
    /// legitimately never reaches the mitt.
    pub fn last_strike_call(&self) -> Option<rules::StrikeCall> {
        self.pitch.last_strike_call
    }

    /// The batted ball's call as announced (`None` before one lands this
    /// play; cleared at the PrePitch reset) — what the umpire at the bag
    /// signals.
    pub fn last_outcome(&self) -> Option<Outcome> {
        self.live.last_outcome
    }

    /// The kind of the pitch in flight or just judged (`None` before the
    /// release and after the PrePitch reset) — the speed read-out's source.
    /// Whether the batter is squared around to bunt this pitch.
    pub fn bunting(&self) -> bool {
        self.duel.bunt.is_some()
    }

    pub fn pitch_kind(&self) -> Option<rules::PitchKind> {
        self.pitch.kind
    }

    /// The pitch in flight's release-speed multiplier from the pitcher's
    /// fatigue (1.0 for a fresh arm) — the radar gun reads it.
    pub fn pitch_fatigue_scale(&self) -> f32 {
        1.0 - self.pitch.speed_fade
    }

    /// Which beat the current result pause is showing (`None` outside a
    /// result pause).
    pub fn result_beat(&self) -> Option<ResultBeat> {
        self.beat
    }

    /// The full length of the current result pause in seconds — the hold
    /// plus the curtain if this beat dips — so a read-out can live exactly
    /// as long as its beat. Outside a result pause, the timer's length is
    /// whatever the phase last armed (the Coach reads it only in Result).
    pub fn result_pause_secs(&self) -> f32 {
        let curtain = match self.beat {
            Some(beat) if beat.dips() => beat.curtain_secs(),
            _ => 0.0,
        };
        // A steal's throw holds the pause until its tag, then re-arms it.
        let throw = match &self.duel.throw {
            Some(t) if t.kind == DuelThrowKind::Steal => t.timing.total_secs(),
            _ => 0.0,
        };
        self.timer.duration().as_secs_f32() + curtain + throw
    }

    /// Whether the walk-up between plate appearances is on: the ball is
    /// held and the incoming batter is being introduced.
    pub fn walkup_active(&self) -> bool {
        self.walkup.is_some()
    }

    /// Seconds into the current result pause (0 outside one) — the clock a
    /// presentation beat inside the pause is staged on (the strikeout
    /// walk-off starts a beat after the call).
    pub fn result_elapsed_secs(&self) -> f32 {
        if self.phase == Phase::Result {
            self.timer.elapsed_secs()
        } else {
            0.0
        }
    }

    /// Whether the curtain closing now is the themed wipe (the plate
    /// appearance is over and the next batter walks up) rather than the
    /// plain dip between pitches.
    pub fn curtain_is_wipe(&self) -> bool {
        self.beat.is_some_and(ResultBeat::ends_plate_appearance)
    }

    /// How far the curtain has closed at the end of a dipping result pause:
    /// `Some(0.0..=1.0)` while it is closing (1.0 = fully black, the frame
    /// the phase flips), `None` at every other time — the presentation's
    /// only cue; it fades the curtain back out on its own once this is
    /// `None` again.
    pub fn curtain_progress(&self) -> Option<f32> {
        self.curtain.as_ref().map(Timer::fraction)
    }

    /// Test-only constructor for camera/flow unit tests that need a `Play`
    /// in a given phase without driving the whole machine there.
    #[cfg(test)]
    pub fn test_play(phase: Phase, pitch_gloved: bool) -> Self {
        Self {
            phase,
            pitch: PitchState {
                gloved: pitch_gloved,
                ..PitchState::default()
            },
            ..Self::default()
        }
    }

    /// Test-only: a `Play` parked in a result pause of the given beat with
    /// the curtain `progress` of the way closed (`None` = not closing).
    #[cfg(test)]
    pub fn test_result(beat: ResultBeat, progress: Option<f32>) -> Self {
        let curtain = progress.map(|p| {
            let secs = beat.curtain_secs();
            let mut t = Timer::from_seconds(secs, TimerMode::Once);
            t.set_elapsed(std::time::Duration::from_secs_f32(secs * p));
            t
        });
        Self {
            phase: Phase::Result,
            beat: Some(beat),
            curtain,
            ..Self::default()
        }
    }

    /// Test-only: a `Play` parked in a walk-up hold.
    #[cfg(test)]
    pub fn test_walkup() -> Self {
        Self {
            phase: Phase::PrePitch,
            walkup: Some(Timer::from_seconds(WALKUP_SECS, TimerMode::Once)),
            ..Self::default()
        }
    }

    /// Test-only: force the phase directly, without driving the machine
    /// there — used to exercise `scenario_safe`'s refusal while live.
    #[cfg(test)]
    pub fn force_phase_for_test(&mut self, phase: Phase) {
        self.phase = phase;
    }

    /// The ball is dead: a scenario may safely rewrite the game state.
    pub fn scenario_safe(&self) -> bool {
        matches!(self.phase, Phase::PrePitch | Phase::Result)
    }

    /// Resets to a fresh at-bat over the given base state — the scenario
    /// library's seam ([`crate::game::scenario::apply_to_world`]).
    pub fn reset_for_scenario(&mut self, bases: &Bases, rules: &Ruleset) {
        *self = Play::default();
        self.duel.hold = pitch::steal_window_for(bases, rules);
    }
}

/// The live leadoff state, shared with the runner visuals and the CPU: the
/// offense holding Down stretches the lead runner off the bag — a longer lead
/// for the steal race, and a longer dive back on a pickoff.
#[derive(Resource)]
pub struct LeadState {
    pub extended: bool,
    /// The offense called a steal with the running-game button: the runner
    /// stretches his lead and goes on first movement. Latched until the
    /// pitch is thrown (or a pickoff throw sends him back to the bag).
    pub called: bool,
    /// How far off the bag the lead runner stands (regulation metres): it
    /// shuffles out while a stretch is held during the steal window and back
    /// once it is let go (`rules::shuffle_lead`).
    pub lead_m: f32,
}

impl Default for LeadState {
    fn default() -> Self {
        Self {
            extended: false,
            called: false,
            lead_m: rules::LEAD_NORMAL_M,
        }
    }
}

impl Default for Play {
    fn default() -> Self {
        Self {
            phase: Phase::PrePitch,
            timer: Timer::from_seconds(RESULT_SECS, TimerMode::Once),
            resolved: false,
            beat: None,
            curtain: None,
            walkup: None,
            pitch: PitchState::default(),
            duel: DuelState::default(),
            live: LiveState::default(),
            walk_off: false,
        }
    }
}

// ── Events ────────────────────────────────────────────────────────────────────

/// The emotional register of a banner. Flow decides *what happened*; the UI
/// maps the tone onto the active theme's palette — flow knows no colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    /// The batter came out ahead (hits).
    Good,
    /// The batter was retired (outs, strikeouts).
    Bad,
    /// Routine count traffic (balls, strikes, fouls).
    Info,
    /// The big moments (home runs, walks forced in).
    Epic,
}

/// Fired once per contact put in play: what physics alone settled (home run
/// or live ball) plus the predicted landing point. Fielder and runner
/// choreography key off this — the *call* comes later, from the live play.
#[derive(Message, Clone, Copy)]
pub struct BallInPlayEvent {
    pub kind: rules::ContactKind,
    pub landing: Vec3,
    /// The ball's velocity off the bat (m/s) — the infield reads a
    /// grounder's roll path from it (`rules::ground_intercept`).
    pub launch: Vec3,
    /// The baserunning shape of the ball off the bat (grounder / catchable fly
    /// / deep fly), for the runner rigs' break reads. Cosmetic only — the call
    /// still comes from the live-play races. Meaningful for a fair live ball.
    pub contact_class: rules::ContactClass,
}

/// Physical reports from the fielding simulation. Fielding never touches the
/// score or bases — it says what happened on the grass, and the rules decide
/// what it means.
#[derive(Message, Clone, Copy)]
pub enum LiveBallEvent {
    /// Gloved on the fly at `pos` (before the first bounce) by a fielder
    /// whose arm is `arm` times an average one (`Ratings::arm_factor`) —
    /// the arm a tag-up throw home is raced at.
    Caught { pos: Vec3, arm: f32 },
    /// First bounce at `pos` — the fair/foul call point.
    Landed { pos: Vec3 },
    /// The gathered ball was thrown from `pos` at `base` (`base_count()` =
    /// home), `race_time` seconds after contact on the shared race clock.
    /// Auto-throws backdate `race_time` to the gather instant (the analytic
    /// defense throws promptly); manual throws pay for every held moment.
    Thrown {
        pos: Vec3,
        base: usize,
        race_time: f32,
        /// When the ball first touched down, on the contact clock (0 if it
        /// never did) — where a runner held halfway starts his read.
        landed_secs: f32,
        /// The thrower's arm as a multiple of an average one
        /// (`Ratings::arm_factor`): the race runs at his throw speed.
        arm: f32,
        /// A player held the throw too long and it got away
        /// (`rules::overthrown`): nobody is out and everyone moves up.
        wild: bool,
    },
    /// The thrown ball (relay leg included) has been received and the play
    /// is physically dead — the cue [`resolve_live_play`] waits for before
    /// announcing a call decided at the throw.
    Settled,
}

/// The pitch ended untouched and the catcher gloved it — cosmetic (the call
/// was already made from the crossing), fired for the glove-pop sound.
#[derive(Message, Clone, Copy)]
pub struct PitchCaughtEvent;

/// A judged swing: fired on *every* swing the batter offers at a pitch,
/// whiffs included. Carries the graded [`rules::ContactQuality`], who was
/// batting, and the signed swing timing (`dt_ms`, early = negative) so
/// presentation systems (fx/audio/camera, later tasks) can react without
/// re-deriving the timing. The rules/physics consequence is applied at the
/// swing site in [`pitch::pitch_live`]; this event is a read-only report.
#[derive(Message, Clone, Copy)]
pub struct ContactEvent {
    pub quality: rules::ContactQuality,
    pub batting_team: Team,
    pub dt_ms: f32,
}

/// A transient on-screen message (e.g. "STRIKE!", "BALL", "HOME RUN!").
#[derive(Message, Clone)]
pub struct PlayBanner {
    pub text: String,
    pub tone: BannerTone,
    /// A second line the banner swaps to partway through its beat — the
    /// score after a run-scoring play ("AWAY 2  -  HOME 0"), the way the
    /// reference replaces SAFE! with the score (TODO 104). Flow supplies
    /// the words; presentation owns the timing.
    pub follow_up: Option<String>,
}

impl PlayBanner {
    pub fn new(text: impl Into<String>, tone: BannerTone) -> Self {
        Self {
            text: text.into(),
            tone,
            follow_up: None,
        }
    }

    /// Attach the line the banner swaps to partway through its beat.
    pub fn with_follow_up(mut self, text: impl Into<String>) -> Self {
        self.follow_up = Some(text.into());
        self
    }
}

/// Puts the batter due up (his roster card's ratings) into [`Bases`], so
/// every race on contact runs at his own speed, his batting side into
/// [`AtBat`] (a switch-hitter's against this pitcher), and the pitcher's arm
/// into [`OnMound`]. Writes only when he changes, keeping `Bases` change detection
/// (the runner mirror's cue) quiet. The side changes only before a pitch:
/// the order advances the moment a plate appearance ends, but the man who
/// just struck out is still the one walking off, and the reaction shot and
/// the defense's jog back are his until the next batter steps in.
fn sync_batter(
    play: Res<Play>,
    rosters: Option<Res<crate::game::roster::Rosters>>,
    order: Res<BattingOrder>,
    score: Res<crate::game::ScoreBoard>,
    mut bases: ResMut<Bases>,
    mut at_bat: ResMut<AtBat>,
    mut on_mound: ResMut<OnMound>,
) {
    let Some(rosters) = rosters else {
        return;
    };
    let team = score.batting_team();
    let card = rosters.team(team).batting(order.current(team));
    let batter = card.ratings.runner();
    if bases.batter() != batter {
        bases.set_batter(batter);
    }
    if play.phase == Phase::PrePitch {
        let throws = rosters.team(score.fielding_team()).card(0).throws;
        let bats = card.bats.against(throws);
        if at_bat.0 != bats {
            at_bat.0 = bats;
        }
        if on_mound.0 != throws {
            on_mound.0 = throws;
        }
    }
}

// ── Weather ───────────────────────────────────────────────────────────────────

/// Keeps every game calm ([`rules::Wind`] stays zero). Every headless test
/// harness inserts it — scripted e2e batted balls are aimed at a set
/// fielder's spot, and a breeze would carry them off it — and the sims that
/// measure the economy (`balance_sim`, `realism_sim`) remove it so they
/// play in the weather a real game gets.
#[derive(Resource, Default)]
pub struct CalmWind;

/// The wind for a game from two uniform draws in 0..1: 2–14 mph, mostly
/// light (2 + 12·u², 6 mph on average — MLB parks' season-average
/// game-time winds run from about 2.5 to 12 mph, per docs/BASEBALL.md
/// "Wind"), from any direction.
/// Fair weather's draw (`Weather::Fair`'s 2–14 mph); the game draws
/// through [`wind_in_range`].
#[cfg(test)]
pub(crate) fn wind_from(u_speed: f32, u_dir: f32) -> Vec3 {
    wind_in_range(u_speed, u_dir, (2.0, 14.0))
}

/// The wind for a weather's own speed range (`Weather::spec`): `min +
/// (max − min)·u²` mph, so most days sit near the light end of it.
pub(crate) fn wind_in_range(u_speed: f32, u_dir: f32, (min, max): (f32, f32)) -> Vec3 {
    let mph = min + (max - min) * u_speed.clamp(0.0, 1.0).powi(2);
    let theta = std::f32::consts::TAU * u_dir;
    Vec3::new(theta.sin(), 0.0, theta.cos()) * mph * rules::MPS_PER_MPH
}

/// Draws the day as a game starts: the chosen weather's temperature
/// ([`crate::game::weather::Conditions`]) and a wind from its speed range.
/// Deterministic for a given game count and start time, so a headless sim
/// replays exactly.
fn draw_wind(
    mut wind: ResMut<rules::Wind>,
    calm: Option<Res<CalmWind>>,
    settings: Option<Res<crate::game::settings::Settings>>,
    mut conditions: Option<ResMut<crate::game::weather::Conditions>>,
    time: Res<Time>,
    mut games: Local<u32>,
) {
    *games += 1;
    let weather = settings.map_or_else(Default::default, |s| s.weather);
    if let Some(conditions) = conditions.as_mut() {
        **conditions = crate::game::weather::Conditions::for_weather(weather);
    }
    if calm.is_some() {
        *wind = rules::Wind::default();
        return;
    }
    let seed = *games as f32 * 7.31 + time.elapsed_secs() * 0.37;
    let u = |k: f32| crate::game::ai::hash01(seed + k);
    *wind = rules::Wind(wind_in_range(u(0.0), u(3.7), weather.spec().wind_mph));
}

/// Spots the walk-off: in the bottom of the last scheduled inning or any
/// extra one, the home side goes from not leading to leading — the game is
/// over the moment that run scores (per docs/BASEBALL.md, "Walk-offs").
/// Raises the WALK-OFF! banner once and marks [`Play::is_walk_off`] for the
/// celebration; the call itself (and GAME OVER) stays with the umpire and
/// the result gate.
fn watch_walk_off(
    score: Res<crate::game::ScoreBoard>,
    rules_res: Res<Ruleset>,
    mut play: ResMut<Play>,
    mut banner: MessageWriter<PlayBanner>,
    mut was_leading: Local<Option<bool>>,
) {
    let home_leads = score.home_runs > score.away_runs;
    let last_licks = !score.top_of_inning && score.inning >= rules_res.counts.innings;
    let before = was_leading.replace(home_leads);
    if last_licks && home_leads && before == Some(false) && !play.walk_off {
        play.walk_off = true;
        banner.write(PlayBanner::new("WALK-OFF!", BannerTone::Epic));
    }
}

/// Weighs every play that scores into [`BestPlay`] for the final card's
/// "play of the game": the runs it scored, when, whether it put the batting
/// side ahead, and whether it walked the game off. The call is the
/// umpire's banner from the same frame.
fn track_best_play(
    score: Res<crate::game::ScoreBoard>,
    rules_res: Res<Ruleset>,
    play: Res<Play>,
    mut banners: MessageReader<PlayBanner>,
    mut best: ResMut<BestPlay>,
    mut last: Local<Option<(u32, u32, u32, bool)>>,
) {
    let call = banners
        .read()
        .map(|b| b.text.clone())
        .filter(|t| t != "WALK-OFF!")
        .last();
    let now = (
        score.home_runs,
        score.away_runs,
        score.inning,
        score.top_of_inning,
    );
    let Some((home, away, inning, top)) = last.replace(now) else {
        return;
    };
    // The side that was batting when the runs crossed.
    let (scored, margin_before, margin_after) = if top {
        (
            score.away_runs.saturating_sub(away),
            away as i32 - home as i32,
            score.away_runs as i32 - score.home_runs as i32,
        )
    } else {
        (
            score.home_runs.saturating_sub(home),
            home as i32 - away as i32,
            score.home_runs as i32 - score.away_runs as i32,
        )
    };
    if scored == 0 {
        return;
    }
    let walk_off = play.is_walk_off();
    let call = call.unwrap_or_else(|| format!("+{scored}"));
    let call = if walk_off {
        format!("WALK-OFF!  {call}")
    } else {
        call
    };
    best.offer(
        &PlayFacts {
            runs: scored,
            inning,
            innings: rules_res.counts.innings,
            go_ahead: margin_before <= 0 && margin_after > 0,
            walk_off,
            home_run: play.is_home_run(),
        },
        &call,
        top,
    );
}

/// What [`track_mojo`] remembers between frames: whose plate appearance
/// is on, and the half-inning, outs and runs as of last frame.
#[derive(Clone, Copy, PartialEq)]
struct PaWatch {
    team: Team,
    slot: u32,
    half: (u32, bool),
    outs: u32,
    runs: u32,
}

impl PaWatch {
    fn now(score: &crate::game::ScoreBoard, order: &BattingOrder, team: Team) -> Self {
        Self {
            team,
            slot: order.current(team),
            half: (score.inning, score.top_of_inning),
            outs: score.outs,
            runs: match team {
                Team::Home => score.home_runs,
                Team::Away => score.away_runs,
            },
        }
    }
}

/// Feeds every finished plate appearance into [`Mojo`]. Flow advances the
/// batting order in the same frame it makes the call, so a PA ended when
/// the watched batter's slot moves on, and the call is whatever changed
/// since last frame: an out made (or the half-inning ending on it) is a
/// failure, reaching base clean a success, plus any runs that scored.
/// A half-inning that ends with no PA finished (a runner caught for the
/// third out) just moves the watch to the next batter.
fn track_mojo(
    score: Res<crate::game::ScoreBoard>,
    order: Res<BattingOrder>,
    mut mojo: ResMut<Mojo>,
    mut watch: ResMut<MojoWatch>,
) {
    let watch = &mut watch.0;
    let Some(prev) = *watch else {
        *watch = Some(PaWatch::now(&score, &order, score.batting_team()));
        return;
    };
    let same = PaWatch::now(&score, &order, prev.team);
    if same.slot != prev.slot {
        let half_over = same.half != prev.half;
        let out_made = half_over || same.outs > prev.outs;
        let runs = same.runs.saturating_sub(prev.runs);
        mojo.record(
            prev.team,
            prev.slot,
            PaResult {
                reached: !out_made,
                runs,
            },
        );
    }
    *watch = Some(PaWatch::now(&score, &order, score.batting_team()));
}

/// [`track_mojo`]'s watch, a resource (not a `Local`) so a new game starts
/// it fresh: a watch carried over from the last game read the reset batting
/// order as a finished plate appearance on the first frame.
#[derive(Resource, Default)]
struct MojoWatch(Option<PaWatch>);

fn reset_mojo_watch(mut watch: ResMut<MojoWatch>) {
    watch.0 = None;
}

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Marks the flow chain below — `pre_pitch`, `wind_up`, `pitch_live`,
/// `in_play`, `resolve_live_play`, and `result_phase` all mutate
/// `Play::phase` somewhere in this tuple. Consumers that read `Play::phase`
/// and must see this frame's flip (not last frame's) order
/// `.after(PhaseSet)` — the `player::IdentitySet` pattern. In particular
/// `player::PlayerPlugin`'s batter chain needs this: `batter_stance`'s
/// continuation-cut arm (and `batter_fidgets`, and `trigger_swing`'s
/// stance-only swing gate) must see the *same-frame* `PrePitch -> WindUp`
/// flip `pre_pitch` writes, or the multi-threaded executor's ambiguous
/// worker-timing tie-break can run the batter chain first and leave a
/// fidget clip in place for a frame right at the windup.
#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhaseSet;

pub struct FlowPlugin;

impl Plugin for FlowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Play>()
            .init_resource::<Bases>()
            .init_resource::<BattingOrder>()
            .init_resource::<AtBat>()
            .init_resource::<OnMound>()
            .init_resource::<LeadState>()
            .init_resource::<CpuConfig>()
            .init_resource::<CpuState>()
            .init_resource::<Mojo>()
            .init_resource::<MojoWatch>()
            .init_resource::<crate::game::fatigue::Fatigue>()
            .init_resource::<BestPlay>()
            .init_resource::<crate::game::weather::Conditions>()
            .add_message::<BallInPlayEvent>()
            .add_message::<LiveBallEvent>()
            .add_message::<PitchCaughtEvent>()
            .add_message::<ContactEvent>()
            .add_message::<PlayBanner>()
            .add_systems(
                crate::game::game_start(),
                (
                    pitch::reset_flow,
                    reset_cpu_clock,
                    apply_difficulty,
                    draw_wind,
                    reset_mojo_watch,
                ),
            )
            .add_systems(
                Update,
                (track_mojo, watch_walk_off, track_best_play)
                    .chain()
                    .after(PhaseSet)
                    .in_set(crate::game::GameplayOrder::Flow)
                    .run_if(in_state(GameState::Playing)),
            )
            .add_systems(
                Update,
                // CPU intent is written first so pitching/batting see it this
                // frame. `adapt_swings` sits after `wind_up` (not right after
                // `cpu_offense`) so it reads the *post-flip* phase on the
                // exact frame `wind_up` moves WindUp -> Pitch — otherwise a
                // human's one-frame `action` edge lands while the adapter
                // still sees the stale WindUp phase and gets silently
                // dropped (pitch_live used to run after wind_up too, so this
                // restores that same-frame delivery). It still reads
                // `cpu_offense`'s intent write from earlier this frame.
                (
                    bullpen::cpu_bullpen,
                    sync_batter,
                    tick_cpu_clock,
                    cpu_defense,
                    cpu_offense,
                    pitch::pre_pitch,
                    pitch::wind_up,
                    crate::game::batting::adapt_swings,
                    pitch::pitch_live,
                    pitch::catcher_receives,
                    pitch::hold_gloved_pitch,
                    (
                        basepaths::open_live_run,
                        live::in_play,
                        live::latch_runner_orders,
                        live::announce_wall_bang,
                        basepaths::run_the_bases,
                        live::resolve_live_play,
                        basepaths::call_live_run,
                    )
                        .chain(),
                    pitch::steal_throw,
                    result::result_phase,
                )
                    .chain()
                    .in_set(PhaseSet)
                    .in_set(crate::game::GameplayOrder::Flow)
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
