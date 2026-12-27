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
    Bases, ContactClass, Outcome, OutKind, Runner, RunnerBreak, RunnerCall, TagUp, read_depth,
    runner_break,
};
use crate::game::variant::{FieldSpec, PaceTuning};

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
/// From this far short of his bag (as a share of the leg) he decides
/// whether to go on round it.
const ROUND_FRAC: f32 = 0.3;
/// Everybody standing on a bag and the ball in a glove for this long: the
/// play is over.
const QUIET_SECS: f32 = 0.7;
/// How near a fielder with the ball has to be to a stranded runner to run
/// at him rather than throw (m).
const RUN_DOWN_M: f32 = 9.0;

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
    /// Sent or called back by the player: his own read waits until he is
    /// there.
    ordered: bool,
    /// Seconds before he starts (the batter leaving the box).
    wait: f32,
}

impl LiveRunner {
    fn origin_station(&self) -> usize {
        self.origin.map_or(0, |b| b + 1)
    }

    fn running(&self) -> bool {
        self.fate == Fate::Running
    }

    /// Where he is headed, in stations.
    fn target(&self) -> f32 {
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
    Out { station: usize, how: LiveOut },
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
            (Some(LiveOut::Tag), None) if self.batter > 0 => {
                Outcome::Out(OutKind::Stretching {
                    advanced: self.batter as u32,
                })
            }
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
    quiet: f32,
    /// Runs that end the game (a walk-off), when there is such a number.
    enough_runs: Option<u32>,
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
                    ordered: false,
                    wait: 0.0,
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
            ordered: false,
            wait: pace.reaction_secs,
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
            enough_runs,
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
            r.ordered = false;
            r.goal = bag;
            r.owes_touch = (r.at - bag as f32).abs() > 0.02;
        }
        let batter = self.runners.len() - 1;
        vec![self.put_out(batter, 0, LiveOut::Caught)]
    }

    fn put_out(&mut self, i: usize, station: usize, how: LiveOut) -> LiveCall {
        let r = &mut self.runners[i];
        // Out before he reached first, or on a force: no run counts if it
        // is the third out (OBR 5.08(a)).
        self.last_out_forced =
            matches!(how, LiveOut::Force | LiveOut::Caught) || (r.origin.is_none() && r.touched == 0);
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
        self.runners.iter().filter(|r| r.fate == Fate::Scored).count() as u32
    }

    /// A player's call. `toward` is the station the stick points at: the
    /// man sent is the one who would get there next, the man called back
    /// the last one past the bag before it. With no direction it is the lead
    /// runner's. Returns whether anyone took it.
    pub fn order(&mut self, call: RunnerCall, toward: Option<usize>) -> bool {
        let home = self.home();
        let pick = match (call, toward) {
            (RunnerCall::Neutral, _) => return false,
            (_, None) => self.runners.iter().position(LiveRunner::running),
            (RunnerCall::Send, Some(st)) => self
                .runners
                .iter()
                .position(|r| r.running() && r.at < st as f32 - 0.01),
            (RunnerCall::Hold, Some(st)) => self
                .runners
                .iter()
                .rposition(|r| r.running() && r.at > st as f32 - 1.0 && r.at <= st as f32 + 0.99),
        };
        let Some(i) = pick else {
            return false;
        };
        let r = &mut self.runners[i];
        if r.owes_touch {
            return false; // Nowhere to go but back.
        }
        let goal = match call {
            RunnerCall::Send => {
                // Already on his way: a second press sends him one further.
                let next = if r.reading.is_some() {
                    r.origin_station() + 1
                } else {
                    r.goal.max(r.at.floor() as usize) + 1
                };
                toward.map_or(next, |st| st.max(r.touched + 1)).min(home)
            }
            _ => r.touched,
        };
        r.reading = None;
        r.goal = goal;
        r.ordered = true;
        self.untangle();
        true
    }

    fn home(&self) -> usize {
        // The batter's line-up of stations ends one past the last bag; the
        // lead runner can't have started past it.
        self.home_station
    }
}
