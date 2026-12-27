//! Live base running: runners who are where they are, and outs that happen
//! when the ball and a runner really meet.
//!
//! The race rules in `resolve` decide a whole play the moment the throw
//! leaves the hand. That is right for a game that runs the bases for you; it
//! leaves nothing to do for a player who wants to run them, or to chase a
//! man down between second and third. [`LiveRun`] is the other way of doing
//! it, used when a human plays fielding or base running by hand: every
//! runner has a place on the basepath and a bag he is headed for, he moves
//! there at his own speed, and he is out when a fielder with the ball
//! touches the bag he is forced to, touches the bag he left early on a
//! catch, or touches him.
//!
//! It is pure and draws no randomness, like the rest of the rules: `flow`
//! feeds it what the ball is doing, and applies its [`LiveResult`].
//!
//! **Stations.** A place on the path is a number: 0 is the plate, 1 is
//! first, 2 is second ... and one past the last bag is home again.

use bevy::math::{Vec2, Vec3};

use super::{
    Bases, ContactClass, OutKind, Outcome, Runner, RunnerBreak, RunnerCall, TagUp, read_depth,
    runner_break,
};
use crate::game::ScoreBoard;
use crate::game::variant::{FieldSpec, PaceTuning, Ruleset};

/// How close to the middle of a bag the man with the ball is touching it (m).
pub const BAG_TOUCH_M: f32 = 0.9;
/// How close to a runner the man with the ball tags him (m).
pub const TAG_REACH_M: f32 = 1.3;
/// A runner this close to a bag he may stand on is on it (m).
const ON_BAG_M: f32 = 0.5;
/// How much sooner than the ball a runner has to be there to go (s), and
/// how badly he has to be beaten to turn round.
const GO_MARGIN_SECS: f32 = 0.25;
const TURN_BACK_SECS: f32 = 0.15;
/// What turning round between bags costs a man at a run: seeing the throw,
/// planting his foot, and getting up to speed again.
const TURN_SECS: f32 = 0.5;
/// Within this share of a leg of a bag he is only leading off it.
const LEAD_FRAC: f32 = 0.2;
/// From this far short of his bag (as a share of the leg) he decides
/// whether to go on round it.
const ROUND_FRAC: f32 = 0.3;
/// Everybody standing on a bag and the ball in a glove for this long: the
/// play is over.
const QUIET_SECS: f32 = 0.7;
/// The same with the ball lying loose and nobody going anywhere: a player
/// who has walked away doesn't hold the game up.
const IDLE_SECS: f32 = 4.0;
/// How near a fielder with the ball has to be to a stranded runner to run
/// at him rather than throw (m), and how long before the runner is in he
/// gives the ball up to the man on the bag.
const RUN_DOWN_M: f32 = 12.0;
const GIVE_UP_SECS: f32 = 0.4;

/// What has become of a runner on this play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Running,
    Scored,
    Out,
}

/// How a runner was put out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveOut {
    /// The batter's ball was caught.
    Caught,
    /// The bag he had to reach was touched first.
    Force,
    /// He was off the bag he had to go back to after a catch.
    DoubledOff,
    /// Tagged between bags.
    Tag,
}

/// One man on the bases during a live ball.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveRunner {
    /// The bag he started on (0-indexed); `None` for the batter.
    pub origin: Option<usize>,
    /// Who he is, to put back on a bag.
    pub who: Runner,
    /// Where he is, in stations.
    pub at: f32,
    /// The station he is going to.
    pub goal: usize,
    /// The last station he touched.
    pub touched: usize,
    pub fate: Fate,
    /// Reading a ball in the air: how far off his bag he waits, in stations.
    reading: Option<f32>,
    /// He left before the catch and has to touch his bag again.
    pub owes_touch: bool,
    /// The player's call on him: sent (until he gets there) or called back
    /// (until he is sent). His own read waits meanwhile.
    ordered: Option<RunnerCall>,
    /// Seconds before he moves (the batter leaving the box, a man planting
    /// his foot to turn round).
    wait: f32,
    /// The way he last ran: 1 forward, -1 back.
    heading: f32,
}

impl LiveRunner {
    fn origin_station(&self) -> usize {
        self.origin.map_or(0, |b| b + 1)
    }

    fn running(&self) -> bool {
        self.fate == Fate::Running
    }

    /// Where he is headed, in stations.
    pub fn target(&self) -> f32 {
        self.reading
            .map_or(self.goal as f32, |off| self.origin_station() as f32 + off)
    }

    /// Whether he is still, on a bag, with nothing left to do.
    fn at_rest(&self) -> bool {
        self.reading.is_none() && !self.owes_touch && self.at == self.goal as f32
    }
}

/// How soon the ball can get anywhere: it leaves `from` in `secs`, and
/// flies at `speed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BallEta {
    pub from: Vec3,
    pub secs: f32,
    pub speed: f32,
}

impl BallEta {
    /// Seconds until the ball can be at `p`.
    pub fn at(&self, p: Vec3) -> f32 {
        self.secs + flat(self.from, p) / self.speed
    }
}

/// Something the umpires call as it happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveCall {
    /// A runner is out at (or on the way to) this station.
    Out {
        station: usize,
        how: LiveOut,
    },
    Scored,
}

/// What the man with the ball should do, when nobody tells him.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DefensePlay {
    /// Throw to this bag (0-indexed; the base count is home).
    Throw(usize),
    /// Run there with it: to a bag for the out, or at a runner.
    RunTo(Vec3),
    Hold,
}

/// A finished live play.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveResult {
    pub outs: u32,
    pub runs: u32,
    /// Who is on each bag now.
    pub bases: Vec<Option<Runner>>,
    /// The station the batter reached (0 when he is out).
    pub batter: usize,
    /// How the batter was put out, if he was.
    pub batter_out: Option<LiveOut>,
    /// The last runner (not the batter) put out: where, and how.
    pub runner_out: Option<(usize, LiveOut)>,
    /// A throw got away.
    pub error: bool,
}

impl LiveResult {
    /// The nearest thing among the ordinary calls, for everything that only
    /// wants to know what sort of play it was (the umpire's signal, the
    /// replay's choice of plays).
    pub fn as_outcome(&self) -> Outcome {
        let bag = |station: usize| station.saturating_sub(1);
        match (self.batter_out, self.runner_out) {
            (Some(LiveOut::Caught), _) => Outcome::Out(OutKind::Fly {
                deep: false,
                tag: match (self.runs, self.runner_out) {
                    (0, None) => TagUp::Hold,
                    (_, Some(_)) => TagUp::ThrownOut,
                    _ => TagUp::Scores,
                },
            }),
            (Some(_), Some((station, _))) => Outcome::DoublePlay {
                out_base: bag(station),
            },
            (Some(LiveOut::Tag), None) if self.batter > 0 => Outcome::Out(OutKind::Stretching {
                advanced: self.batter as u32,
            }),
            (Some(_), None) => Outcome::Out(OutKind::Ground),
            (None, Some((station, LiveOut::Force))) => Outcome::FieldersChoice {
                out_base: bag(station),
            },
            (None, Some((station, _))) => Outcome::ExtraBase {
                hit: self.batter.max(1) as u32,
                runner: bag(station).saturating_sub(1),
                safe: false,
            },
            (None, None) if self.error => Outcome::ThrowingError,
            (None, None) => Outcome::Hit(self.batter.max(1) as u32),
        }
    }
}

/// Everyone on the bases during one live ball.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveRun {
    /// The men, the most advanced first, the batter last.
    pub runners: Vec<LiveRunner>,
    class: ContactClass,
    outs_before: u32,
    outs_per_half: u32,
    /// The ball has touched the ground.
    down: bool,
    /// The batter's ball was caught.
    caught: bool,
    outs: u32,
    /// The latest out was one no run can score on.
    last_out_forced: bool,
    batter_out: Option<LiveOut>,
    runner_out: Option<(usize, LiveOut)>,
    /// A throw got away on this play.
    pub error: bool,
    /// How long everyone has stood on a bag, with the ball held and at all.
    quiet: f32,
    idle: f32,
    /// Runs that end the game (a walk-off), when there is such a number.
    enough_runs: Option<u32>,
    /// The station a run scores at: one past the last bag.
    home: usize,
}

/// What the ball is doing this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveBall {
    /// How soon the defense can have it anywhere.
    pub eta: BallEta,
    /// Where the man with it in his glove stands, if anyone has it.
    pub held: Option<Vec3>,
}

/// Who thinks for the runners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunnerMinds {
    /// They read the ball themselves; otherwise nobody goes past the bag he
    /// is forced to unless he is sent.
    pub own_reads: bool,
    /// The stick's call on the batter.
    pub batter: RunnerCall,
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// The world position of `station`.
fn station_pos(station: usize, field: &FieldSpec) -> Vec3 {
    if station == 0 {
        Vec3::ZERO
    } else {
        field.bag(station - 1)
    }
}

/// Where someone `at` stations round the bases is standing.
pub fn path_pos(at: f32, field: &FieldSpec) -> Vec3 {
    let home = field.base_count() + 1;
    let from = (at.max(0.0).floor() as usize).min(home);
    let to = (from + 1).min(home);
    station_pos(from, field).lerp(station_pos(to, field), at - from as f32)
}

/// Metres of basepath between two places on it.
fn path_len(a: f32, b: f32, field: &FieldSpec) -> f32 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    (0..=field.base_count())
        .map(|leg| {
            let on = (hi.min(leg as f32 + 1.0) - lo.max(leg as f32)).max(0.0);
            on * field.leg_len(leg)
        })
        .sum()
}

impl LiveRun {
    /// The runners as the ball is hit. `going` is the hit-and-run (they
    /// broke with the pitch), `enough_runs` how many end the game.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bases: &Bases,
        outs: u32,
        outs_per_half: u32,
        going: bool,
        class: ContactClass,
        enough_runs: Option<u32>,
        field: &FieldSpec,
        pace: &PaceTuning,
    ) -> Self {
        let mut runners: Vec<LiveRunner> = (0..bases.count())
            .rev()
            .filter_map(|b| bases.runner(b).map(|who| (b, who)))
            .map(|(b, who)| {
                let station = b + 1;
                let forced = super::is_forced(bases, b);
                let read = if going {
                    RunnerBreak::GoNow
                } else {
                    runner_break(outs, forced, class)
                };
                let to_home = field.base_count() - b;
                LiveRunner {
                    origin: Some(b),
                    who,
                    // He is off the bag already: a walking lead, or most of
                    // the way to a stolen base.
                    at: station as f32 + pace.secondary_lead_frac * if going { 2.5 } else { 1.0 },
                    goal: station + usize::from(read == RunnerBreak::GoNow),
                    touched: station,
                    fate: Fate::Running,
                    reading: match read {
                        RunnerBreak::GoNow => None,
                        RunnerBreak::Halfway => Some(read_depth(to_home, class)),
                        RunnerBreak::TagUp => Some(0.0),
                    },
                    owes_touch: false,
                    ordered: None,
                    wait: 0.0,
                    heading: 1.0,
                }
            })
            .collect();
        runners.push(LiveRunner {
            origin: None,
            who: bases.batter(),
            at: 0.0,
            goal: 1,
            touched: 0,
            fate: Fate::Running,
            reading: None,
            owes_touch: false,
            ordered: None,
            wait: pace.reaction_secs,
            heading: 1.0,
        });
        Self {
            runners,
            class,
            outs_before: outs,
            outs_per_half,
            down: false,
            caught: false,
            outs: 0,
            last_out_forced: false,
            batter_out: None,
            runner_out: None,
            error: false,
            quiet: 0.0,
            idle: 0.0,
            enough_runs,
            home: field.base_count() + 1,
        }
    }

    /// The shape of the ball off the bat.
    pub fn class(&self) -> ContactClass {
        self.class
    }

    /// Whether the ball is still up: neither caught nor down.
    pub fn in_the_air(&self) -> bool {
        !self.down && !self.caught
    }

    /// Whether the man at `i` has to go: everyone behind him, back to the
    /// batter, is still coming.
    pub fn is_forced(&self, i: usize) -> bool {
        let r = &self.runners[i];
        if self.caught || !r.running() || r.touched > r.origin_station() {
            return false;
        }
        (0..r.origin_station()).all(|station| {
            self.runners
                .iter()
                .any(|b| b.origin_station() == station && b.fate != Fate::Out)
        })
    }

    /// The ball is on the ground, fair.
    pub fn landed(&mut self) {
        if !self.in_the_air() {
            return;
        }
        self.down = true;
        for r in &mut self.runners {
            r.reading = None;
        }
    }

    /// The ball was caught: the batter is out, and everyone who left goes
    /// back to touch up before he can go anywhere.
    pub fn catch(&mut self) -> Vec<LiveCall> {
        if !self.in_the_air() {
            return Vec::new();
        }
        self.caught = true;
        for r in self.runners.iter_mut().filter(|r| r.origin.is_some()) {
            let bag = r.origin_station();
            r.reading = None;
            r.ordered = None;
            r.goal = bag;
            r.touched = bag;
            r.owes_touch = (r.at - bag as f32).abs() > 0.02;
        }
        let batter = self.runners.len() - 1;
        vec![self.put_out(batter, 0, LiveOut::Caught)]
    }

    fn put_out(&mut self, i: usize, station: usize, how: LiveOut) -> LiveCall {
        let r = &mut self.runners[i];
        // Out before he reached first, or on a force: no run counts if it
        // is the third out (OBR 5.08(a)).
        self.last_out_forced = matches!(how, LiveOut::Force | LiveOut::Caught)
            || (r.origin.is_none() && r.touched == 0);
        r.fate = Fate::Out;
        r.reading = None;
        self.outs += 1;
        if r.origin.is_none() {
            self.batter_out = Some(how);
        } else {
            self.runner_out = Some((station, how));
        }
        LiveCall::Out { station, how }
    }

    /// Whether this out was the side's last.
    pub fn side_retired(&self) -> bool {
        self.outs_before + self.outs >= self.outs_per_half
    }

    fn runs(&self) -> u32 {
        if self.side_retired() && self.last_out_forced {
            return 0;
        }
        self.runners
            .iter()
            .filter(|r| r.fate == Fate::Scored)
            .count() as u32
    }

    /// A player's call. `toward` is the station the stick points at: the
    /// man sent is the one who would get there next, the man called back is
    /// the one coming from it or standing past it. With no direction it is
    /// the lead runner with somewhere to go. Returns whether anyone took it.
    pub fn order(&mut self, call: RunnerCall, toward: Option<usize>) -> bool {
        let home = self.home;
        let live = |r: &LiveRunner| r.running() && !r.owes_touch;
        let runners = &self.runners;
        let pick = match (call, toward) {
            (RunnerCall::Neutral, _) => None,
            (RunnerCall::Send, None) => runners.iter().position(|r| live(r) && r.goal < home),
            (RunnerCall::Send, Some(st)) => {
                runners.iter().position(|r| live(r) && r.at < st as f32)
            }
            (_, None) => runners.iter().position(|r| live(r) && r.touched > 0),
            (_, Some(st)) => runners
                .iter()
                .position(|r| live(r) && r.touched > 0 && r.touched.abs_diff(st) <= 1),
        };
        let Some(i) = pick else {
            return false;
        };
        let r = &mut self.runners[i];
        r.goal = match (call, toward) {
            (RunnerCall::Send, Some(st)) => st.max(r.touched + 1),
            // Already on his way: a second press sends him one further.
            (RunnerCall::Send, None) => r.goal.max(r.touched).max(r.at as usize) + 1,
            _ => r.touched,
        }
        .min(home);
        r.reading = None;
        r.ordered = Some(call);
        self.untangle();
        true
    }

    /// The nearest man still running ahead of the one at `i`.
    fn ahead(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|&j| self.runners[j].running())
    }

    /// Two men never head for the same bag. A man who has to go (forced, or
    /// sent) pushes the one ahead of him on; anyone else pulls up a bag
    /// short of him.
    fn untangle(&mut self) {
        let mut pushed = vec![false; self.runners.len()];
        for i in (1..self.runners.len()).rev() {
            let Some(j) = self.ahead(i).filter(|_| self.runners[i].running()) else {
                continue;
            };
            let must_go = pushed[i]
                || self.runners[i].ordered == Some(RunnerCall::Send)
                || (!self.in_the_air() && self.is_forced(i));
            let goal = self.runners[i].goal;
            let ahead = &mut self.runners[j];
            if must_go && ahead.goal <= goal && ahead.goal < self.home && !ahead.owes_touch {
                ahead.goal = goal + 1;
                ahead.reading = None;
                ahead.ordered = None;
                pushed[j] = true;
            }
        }
        if self.in_the_air() {
            return; // They wait off their bags; nobody is run off one yet.
        }
        for i in 1..self.runners.len() {
            if let Some(j) = self.ahead(i) {
                let limit = self.runners[j].goal;
                let r = &mut self.runners[i];
                if limit < self.home && r.goal >= limit {
                    r.goal = (limit - 1).max(r.touched);
                }
            }
        }
    }

    /// Runs `dt` seconds of the play. Returns what the umpires call.
    pub fn step(
        &mut self,
        dt: f32,
        ball: &LiveBall,
        minds: RunnerMinds,
        field: &FieldSpec,
        pace: &PaceTuning,
    ) -> Vec<LiveCall> {
        let mut calls = Vec::new();
        if self.side_retired() {
            return calls;
        }
        if !self.in_the_air() {
            for i in 0..self.runners.len() {
                self.read(i, ball, minds, field, pace);
            }
        }
        self.untangle();
        for i in 0..self.runners.len() {
            if self.advance(i, dt, field, pace) {
                calls.push(LiveCall::Scored);
            }
        }
        if let Some(at) = ball.held {
            self.make_outs(at, field, &mut calls);
        }
        let still = !self.in_the_air() && self.runners.iter().all(|r| !r.running() || r.at_rest());
        let held = still && ball.held.is_some();
        self.quiet = if held { self.quiet + dt } else { 0.0 };
        self.idle = if still { self.idle + dt } else { 0.0 };
        calls
    }

    /// One man decides where he is going.
    fn read(
        &mut self,
        i: usize,
        ball: &LiveBall,
        minds: RunnerMinds,
        field: &FieldSpec,
        pace: &PaceTuning,
    ) {
        let forced = self.is_forced(i);
        let home = self.home;
        // A man right behind him has the bag he would go back to.
        let way_back = self
            .runners
            .iter()
            .skip(i + 1)
            .all(|b| !b.running() || b.touched < self.runners[i].touched);
        let r = &mut self.runners[i];
        if !r.running() || r.owes_touch {
            return;
        }
        if forced {
            r.goal = r.goal.max(r.origin_station() + 1);
        }
        if r.ordered.is_some() || !minds.own_reads {
            return;
        }
        let speed = r.who.speed_factor() * pace.runner_speed;
        // How long the ball gets there behind him (negative: ahead of him).
        // A tag takes a moment longer than a foot on the bag.
        let margin = |r: &LiveRunner, station: usize| {
            ball.eta.at(station_pos(station, field)) + pace.tag_apply_secs
                - path_len(r.at, station as f32, field) / speed
        };
        let on_to = r.goal + 1;
        if r.goal < home && r.goal as f32 - r.at <= ROUND_FRAC {
            let call = if r.origin.is_none() {
                minds.batter
            } else {
                RunnerCall::Neutral
            };
            let need = match call {
                RunnerCall::Send => GO_MARGIN_SECS - pace.stretch_grace_secs,
                RunnerCall::Neutral => GO_MARGIN_SECS,
                RunnerCall::Hold => f32::INFINITY,
            };
            if margin(r, on_to) > need {
                r.goal = on_to;
                return;
            }
        }
        if forced || r.touched == 0 || r.at <= r.touched as f32 {
            return;
        }
        // Caught between two bags: whichever he is less beaten to.
        let next = r.touched + 1;
        let (on, back) = (margin(r, next), margin(r, r.touched));
        if r.goal > r.touched && on < 0.0 && back > on + TURN_BACK_SECS && way_back {
            r.goal = r.touched;
        } else if r.goal == r.touched && back < 0.0 && on > back + TURN_BACK_SECS {
            r.goal = next;
        }
    }

    /// Moves one man for `dt` seconds. Returns whether he scored.
    fn advance(&mut self, i: usize, dt: f32, field: &FieldSpec, pace: &PaceTuning) -> bool {
        // Nobody passes the man ahead of him.
        let limit = self
            .ahead(i)
            .map_or(f32::INFINITY, |j| self.runners[j].at - 0.04);
        let home = self.home;
        let r = &mut self.runners[i];
        if !r.running() {
            return false;
        }
        if r.wait > 0.0 {
            r.wait -= dt;
            return false;
        }
        let target = r.target();
        let way = target - r.at;
        if way * r.heading < 0.0 {
            // He turns round, and out between bags, at a run, that costs him
            // a step (off a lead it doesn't).
            r.heading = way.signum();
            if (r.at - r.at.round()).abs() > LEAD_FRAC {
                r.wait = TURN_SECS;
                return false;
            }
        }
        let metres = r.who.speed_factor() * pace.runner_speed * dt;
        if target > r.at {
            let leg = r.at.floor();
            let to = r.at + metres / field.leg_len(leg as usize).max(1.0);
            r.at = to.min(leg + 1.0).min(target).min(limit).max(r.at);
        } else if target < r.at {
            let leg = r.at.ceil() - 1.0;
            let to = r.at - metres / field.leg_len(leg as usize).max(1.0);
            r.at = to.max(leg).max(target);
        }
        let station = r.at as usize;
        if r.at == station as f32 {
            if r.owes_touch && station == r.origin_station() {
                r.owes_touch = false;
            }
            r.touched = r.touched.max(station);
            if r.goal == station && r.ordered == Some(RunnerCall::Send) {
                r.ordered = None;
            }
        }
        if r.touched == home {
            r.fate = Fate::Scored;
            return true;
        }
        false
    }

    /// The man with the ball at `at` puts out everyone he can.
    fn make_outs(&mut self, at: Vec3, field: &FieldSpec, calls: &mut Vec<LiveCall>) {
        for i in 0..self.runners.len() {
            if self.side_retired() {
                return;
            }
            let r = &self.runners[i];
            if !r.running() {
                continue;
            }
            let origin = r.origin_station();
            let on_bag = |station: usize| flat(at, station_pos(station, field)) < BAG_TOUCH_M;
            let here = path_pos(r.at, field);
            let nearest = r.at.round();
            let safe = !r.owes_touch
                && nearest >= 1.0
                && flat(here, station_pos(nearest as usize, field)) < ON_BAG_M;
            let out = if self.is_forced(i) && on_bag(origin + 1) {
                Some((origin + 1, LiveOut::Force))
            } else if r.owes_touch && on_bag(origin) {
                Some((origin, LiveOut::DoubledOff))
            } else if !safe && !self.in_the_air() && flat(at, here) < TAG_REACH_M {
                Some((r.goal.max(1), LiveOut::Tag))
            } else {
                None
            };
            if let Some((station, how)) = out {
                calls.push(self.put_out(i, station, how));
            }
        }
    }

    /// Whether the play is over: the side is out, the winning run is in, or
    /// the ball is held and nobody is going anywhere.
    pub fn is_over(&self) -> bool {
        self.side_retired()
            || self.enough_runs.is_some_and(|n| self.runs() >= n)
            || self.quiet >= QUIET_SECS
            || self.idle >= IDLE_SECS
            || (!self.in_the_air() && self.runners.iter().all(|r| !r.running()))
    }

    /// The play as it stands, scored. A man still between bags is given the
    /// last one he touched.
    pub fn result(&self) -> LiveResult {
        let mut bases = vec![None; self.home - 1];
        let mut batter = 0;
        let mut runs = self.runs();
        let mut taken = 0;
        for r in self.runners.iter().rev().filter(|r| r.running()) {
            let station = r.touched.max(taken + 1);
            taken = station;
            if r.origin.is_none() {
                batter = station;
            }
            match bases.get_mut(station - 1) {
                Some(bag) => *bag = Some(r.who),
                None if !self.side_retired() => runs += 1,
                None => {}
            }
        }
        if let Some(r) = self.runners.iter().find(|r| r.origin.is_none())
            && !r.running()
        {
            // (Out stretching, or all the way round.)
            batter = r.touched;
        }
        LiveResult {
            outs: self.outs,
            runs,
            bases,
            batter,
            batter_out: self.batter_out,
            runner_out: self.runner_out,
            error: self.error,
        }
    }

    /// What the man with the ball should do with it. `ball` is him, his arm
    /// and his release; `run_speed` is his own; `cover_secs` is how long
    /// until someone is on a bag to take a throw (infinite when nobody is
    /// coming).
    pub fn defense_play(
        &self,
        ball: &BallEta,
        run_speed: f32,
        cover_secs: impl Fn(usize) -> f32,
        field: &FieldSpec,
        pace: &PaceTuning,
    ) -> DefensePlay {
        let run_secs = |r: &LiveRunner, station: usize| {
            r.wait.max(0.0)
                + path_len(r.at, station as f32, field) / (r.who.speed_factor() * pace.runner_speed)
        };
        let holder = ball.from;
        // The quicker way to get the ball to a station: on foot, or thrown.
        let get_there = |station: usize| {
            let bag = station_pos(station, field);
            let d = flat(holder, bag);
            let on_foot = (d - BAG_TOUCH_M).max(0.0) / run_speed;
            let thrown = ball.at(bag).max(cover_secs(station - 1));
            if on_foot <= thrown {
                (on_foot, DefensePlay::RunTo(bag))
            } else {
                (thrown, DefensePlay::Throw(station - 1))
            }
        };

        // An out by touching a bag: the furthest man on who is well beaten,
        // or with two away the surest of them.
        let mut best: Option<(f32, DefensePlay)> = None;
        let last_out = self.outs_before + self.outs + 1 >= self.outs_per_half;
        for (i, r) in self.runners.iter().enumerate().filter(|(_, r)| r.running()) {
            let station = if self.is_forced(i) {
                r.origin_station() + 1
            } else if r.owes_touch {
                r.origin_station()
            } else {
                continue;
            };
            let (secs, play) = get_there(station);
            let by = run_secs(r, station) - secs;
            if by > 0.1 && best.is_none_or(|(b, _)| (last_out && by > b) || (b < 0.35 && by > b)) {
                best = Some((by, play));
            }
        }
        if let Some((_, play)) = best {
            return play;
        }

        // A man off his bag: run him down, or have the ball waiting.
        for (i, r) in self.runners.iter().enumerate() {
            if !r.running() || r.at_rest() || self.is_forced(i) || r.goal == 0 {
                continue;
            }
            let here = path_pos(r.at, field);
            let (secs, play) = get_there(r.goal);
            let by = run_secs(r, r.goal) - secs;
            if flat(holder, here) < RUN_DOWN_M && !(0.0..GIVE_UP_SECS).contains(&by) {
                return DefensePlay::RunTo(here);
            }
            if by > -pace.throw_contest_secs {
                return play;
            }
        }

        // Nothing to be had: get it in from the outfield, ahead of anyone
        // still running.
        let depth = flat(holder, Vec3::ZERO);
        let infield = flat(field.bag(1.min(field.base_count() - 1)), Vec3::ZERO) * 1.25;
        if depth > infield {
            let ahead = self
                .runners
                .iter()
                .find(|r| r.running())
                .map_or(2, |r| (r.goal + 1).min(self.home));
            return DefensePlay::Throw(ahead.max(2) - 1);
        }
        DefensePlay::Hold
    }
}

/// Puts a finished live play on the board: the runs, who is on base, and the
/// outs (which end the half once there are enough).
pub fn apply_live(score: &mut ScoreBoard, bases: &mut Bases, rules: &Ruleset, result: &LiveResult) {
    score.add_runs(result.runs);
    super::reset_count(score);
    for (bag, who) in result.bases.iter().enumerate() {
        bases.put(bag, *who);
    }
    let left = rules.counts.outs_per_half.saturating_sub(score.outs);
    for _ in 0..result.outs.min(left) {
        super::charge_out(score, bases, rules);
    }
}

#[cfg(test)]
#[path = "live_run.test.rs"]
mod tests;
