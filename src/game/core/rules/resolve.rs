//! Live-play resolution: catches, gathers, throws, and the runner/aim calls
//! that steer them.

use bevy::math::{Vec2, Vec3};

use crate::game::variant::{FieldSpec, PaceTuning, Ruleset};

use super::{
    AIM_DEADZONE, Bases, HALFWAY_FRAC, INFIELD_GATHER_RADIUS, OutKind, Outcome, POP_RADIUS,
    RunnerCall, RunnerOrders, TAG_UP_MIN_DIST, TagUp, is_fair,
};

/// Whether the runner on (0-indexed) `base` is *forced* to advance: every base
/// behind him back toward home is occupied, so the batter reaching first
/// pushes the whole chain. The runner on first is always forced. Per
/// docs/BASEBALL.md.
pub fn is_forced(bases: &Bases, base: usize) -> bool {
    (0..base).all(|b| bases.is_occupied(b))
}

/// The out recorded when the ball is caught on the fly at `pos`, with the
/// runner on third's tag-up read against the throw home ([`read_tag_up`]).
/// `outs` is the count before the catch; `runners_going` (the hit-and-run
/// flag) means the runners are doubled off instead — nobody tags.
///
/// `lead` is the batting side's call on the runner on third: `Neutral`
/// leaves the tag-up to his read, `Send` tags him whatever the race says,
/// `Hold` keeps him on the bag ([`tag_up_with`]).
pub fn resolve_catch(
    pos: Vec3,
    bases: &Bases,
    outs: u32,
    runners_going: bool,
    lead: RunnerCall,
    field: &FieldSpec,
    rules: &Ruleset,
) -> OutKind {
    if !is_fair(pos, field) {
        return OutKind::FoulPop;
    }
    let dist = Vec2::new(pos.x, pos.z).length();
    let s = field.hit_scale;
    if dist < POP_RADIUS * s {
        return OutKind::Pop;
    }
    let tag = if runners_going {
        TagUp::Hold
    } else {
        tag_up_with(lead, pos, bases, outs, field, rules)
    };
    OutKind::Fly {
        deep: dist >= TAG_UP_MIN_DIST * s,
        tag,
    }
}

/// The runner on third's tag-up on a fly caught at `pos`. He retouches the
/// bag timed to the catch (a running start, no reaction) and races the
/// outfielder's throw home, which still needs the tag put on. He goes when
/// the race is no worse than the send gamble (`send_aggression_secs`) —
/// scoring if he really beats it, thrown out in the gamble's band. With two
/// out the catch ends the inning, so nobody tags. Per docs/BASEBALL.md
/// ("Fewer than two outs, deep fly — tag up").
pub fn read_tag_up(
    pos: Vec3,
    bases: &Bases,
    outs: u32,
    field: &FieldSpec,
    rules: &Ruleset,
) -> TagUp {
    let n = field.base_count();
    if n == 0 || !bases.is_occupied(n - 1) || outs + 1 >= rules.counts.outs_per_half {
        return TagUp::Hold;
    }
    let pace = &rules.pace;
    let runner_at = field.leg_len(n) / (pace.runner_speed * bases.speed_factor(n - 1));
    let throw_at = pace.throw_transfer_secs
        + Vec2::new(pos.x, pos.z).length() / pace.throw_speed
        + pace.tag_apply_secs;
    if runner_at <= throw_at + pace.runner_margin_secs {
        TagUp::Scores
    } else if runner_at <= throw_at + pace.runner_margin_secs + pace.send_aggression_secs {
        TagUp::ThrownOut
    } else {
        TagUp::Hold
    }
}

/// The runner on third's tag-up under the batting side's `call`:
/// `Neutral` is his own [`read_tag_up`]; `Hold` keeps him on the bag;
/// `Send` tags him on any race he can run (a runner there, fewer than two
/// out), scoring if he beats the throw and thrown out if he doesn't.
pub fn tag_up_with(
    call: RunnerCall,
    pos: Vec3,
    bases: &Bases,
    outs: u32,
    field: &FieldSpec,
    rules: &Ruleset,
) -> TagUp {
    match call {
        RunnerCall::Neutral => read_tag_up(pos, bases, outs, field, rules),
        RunnerCall::Hold => TagUp::Hold,
        RunnerCall::Send => {
            let n = field.base_count();
            if n == 0 || !bases.is_occupied(n - 1) || outs + 1 >= rules.counts.outs_per_half {
                return TagUp::Hold;
            }
            match read_tag_up(pos, bases, outs, field, rules) {
                TagUp::Scores => TagUp::Scores,
                // Sent on a race his read would have passed up (or gambled):
                // the throw beats him unless he really outruns it.
                TagUp::ThrownOut | TagUp::Hold => TagUp::ThrownOut,
            }
        }
    }
}

/// One runner aboard reading a hit for a base more than it gives him.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtraBaseRead {
    /// His origin base (0-indexed).
    pub from: usize,
    /// The extra bag he reads for (0-indexed; `base_count()` = home).
    pub to: usize,
    /// He goes for it (the race is no worse than his send gamble).
    pub go: bool,
    /// He beats a throw to that bag.
    pub beats_throw: bool,
    /// A throw to that bag arrives in time to be worth making.
    pub contested: bool,
}

/// The lead runner's read on a `hit_bases` hit gathered at `pos`,
/// `gather_time` seconds after contact: the most advanced runner the hit
/// doesn't already score reads whether one more base (second to home on a
/// single, first to third, first to home on a double) beats the throw there.
/// He starts from his secondary lead, breaking at the bat with two out and a
/// reaction later otherwise — except that with fewer than two out a ball
/// in the air holds him halfway until it drops (`landed_secs`, the first
/// touchdown on the contact clock; a grounder's comes almost at once), per
/// docs/BASEBALL.md "Baserunning after contact". The throw needs its
/// transfer, flight and the tag. `None` with nobody to read, or on a hit-and-run, whose jump already
/// bought the runners their extra base. The real-game benchmark is MLB's
/// ~41% extra bases taken (docs/BASEBALL.md "Taking the extra base").
#[allow(clippy::too_many_arguments)]
pub fn read_extra_base(
    pos: Vec3,
    gather_time: f32,
    landed_secs: f32,
    bases: &Bases,
    hit_bases: u32,
    outs: u32,
    runners_going: bool,
    field: &FieldSpec,
    pace: &PaceTuning,
) -> Option<ExtraBaseRead> {
    if runners_going {
        return None;
    }
    let n = field.base_count();
    let hit = hit_bases as usize;
    let from = (0..n)
        .rev()
        .find(|&b| bases.is_occupied(b) && b + hit < n)?;
    let to = from + hit + 1;
    // His run, leg by leg; the lead and the halfway hold are fractions of
    // the first leg, the one he stands on.
    let run = field.run_len(Some(from), to);
    let first_leg = field.leg_len(from + 1);
    let speed = pace.runner_speed * bases.speed_factor(from);
    let runner_at = if outs >= 2 {
        // Two out: he runs on contact, whatever the ball does.
        (run - first_leg * pace.secondary_lead_frac) / speed
    } else {
        // Fewer than two out he breaks a reaction after the bat — but on a
        // ball in the air only as far as halfway, where he can still get
        // back if it's caught, and he goes on from there once it drops.
        let on_contact = pace.reaction_secs + (run - first_leg * pace.secondary_lead_frac) / speed;
        let from_halfway =
            landed_secs + pace.reaction_secs + (run - first_leg * HALFWAY_FRAC) / speed;
        on_contact.max(from_halfway)
    };
    let bag = home_or_base(to, field);
    let throw_at = gather_time
        + pace.throw_transfer_secs
        + Vec2::new(bag.x - pos.x, bag.z - pos.z).length() / pace.throw_speed
        + pace.tag_apply_secs;
    let beats_throw = runner_at <= throw_at + pace.runner_margin_secs;
    // "Never make the first or third out at third base": with nobody or two
    // out, a runner headed for third goes only on a race he wins — the
    // gamble is for home, or for third with one out (docs/BASEBALL.md).
    let gamble = if to == 2 && outs != 1 {
        0.0
    } else {
        pace.send_aggression_secs
    };
    Some(ExtraBaseRead {
        from,
        to,
        go: runner_at <= throw_at + pace.runner_margin_secs + gamble,
        beats_throw,
        contested: throw_at <= runner_at + pace.throw_contest_secs,
    })
}

/// The batter-vs-throw race once a fair ball is gathered at `pos`,
/// `gather_time` seconds after contact. Infield gathers contest the out at
/// first; deeper gathers concede it (nobody throws a clean outfield single to
/// first) and the batter stretches for every extra base the throw can't beat.
/// He runs at his own speed (`bases.batter()`).
pub fn resolve_gathered(
    pos: Vec3,
    gather_time: f32,
    bases: &Bases,
    field: &FieldSpec,
    rules: &Ruleset,
) -> Outcome {
    let speed = rules.pace.runner_speed * bases.batter().speed_factor();
    // `base` bags from the plate (1 = first), leg by leg.
    let runner_at = |base: usize| rules.pace.reaction_secs + field.run_len(None, base - 1) / speed;
    let throw_at = |target: Vec3| {
        gather_time
            + rules.pace.throw_transfer_secs
            + Vec2::new(target.x - pos.x, target.z - pos.z).length() / rules.pace.throw_speed
    };
    let safe = |base: usize| {
        field
            .base_positions
            .get(base - 1)
            .is_some_and(|bp| runner_at(base) <= throw_at(*bp) + rules.pace.runner_margin_secs)
    };

    let from_home = Vec2::new(pos.x, pos.z).length();
    if from_home < INFIELD_GATHER_RADIUS * field.hit_scale && !safe(1) {
        // Beaten to the bag (or, on the front lawn, beaned on the way).
        return Outcome::Out(if rules.counts.peg_outs {
            OutKind::Pegged
        } else {
            OutKind::Ground
        });
    }
    let mut bases = 1;
    while bases < field.base_count() && safe(bases + 1) {
        bases += 1;
    }
    Outcome::Hit(bases as u32)
}

/// The base the defense throws to for the most reasonable out once a fair
/// ball is gathered at `pos`, `gather_time` seconds after contact: the lead
/// *force* out the throw can still beat. When no out is winnable anywhere,
/// the throw goes ahead of the batter to the bag he will end on — first on a
/// single (the conventional play), second on a stand-up double, and so on —
/// so the defense visibly makes the attempt even on a conceded hit.
/// When the lead runner reads the hit for an extra base ([`read_extra_base`])
/// and the throw there is close enough to contest, the throw goes to his bag
/// instead — the play at the plate. `runners_going` marks a hit-and-run
/// jump, which takes the runner forces off the table; `outs` is the count
/// before the play. 0-indexed into `base_positions`; `base_count()` means
/// home plate (bases loaded, force at the plate). Pure choreography
/// guidance — the call itself comes from [`resolve_thrown`].
#[allow(clippy::too_many_arguments)]
pub fn throw_target(
    pos: Vec3,
    gather_time: f32,
    landed_secs: f32,
    bases: &Bases,
    runners_going: bool,
    outs: u32,
    field: &FieldSpec,
    pace: &PaceTuning,
) -> usize {
    // Every forced runner (batter included) sprints exactly one base from a
    // standing start at contact — minus the jump when the runners broke
    // with the windup — each at his own speed.
    let throw_at = |target: Vec3| {
        gather_time
            + pace.throw_transfer_secs
            + Vec2::new(target.x - pos.x, target.z - pos.z).length() / pace.throw_speed
    };
    let base_pos = |b: usize| home_or_base(b, field);

    // Take the biggest force out the throw still beats — only ever an
    // infield play, as in [`resolve_thrown`]. The batter never has the
    // jump, so first base races on the standing-start clock.
    let infield = Vec2::new(pos.x, pos.z).length() < INFIELD_GATHER_RADIUS * field.hit_scale;
    let mut b = lead_force(bases, field);
    loop {
        let clock = forced_runner_at(
            field.leg_len(b),
            b != 0 && runners_going,
            forced_speed(bases, b),
            pace,
        );
        if infield && clock > throw_at(base_pos(b)) + pace.runner_margin_secs {
            return b;
        }
        if b == 0 {
            // No out is winnable anywhere: throw ahead of the batter, to
            // the bag he'll finish on (the same walk [`resolve_thrown`]
            // concedes) — the play the crowd expects to see attempted.
            let batter_speed = forced_speed(bases, 0) * pace.runner_speed;
            let batter_reaches =
                |base: usize| pace.reaction_secs + field.run_len(None, base - 1) / batter_speed;
            let safe = |base: usize| {
                field.base_positions.get(base - 1).is_some_and(|bp| {
                    batter_reaches(base) <= throw_at(*bp) + pace.runner_margin_secs
                })
            };
            let mut n = 1;
            while n < field.base_count() && safe(n + 1) {
                n += 1;
            }
            // A runner sent for the extra base draws the throw when it
            // can still get him — the close play at the plate.
            let read = read_extra_base(
                pos,
                gather_time,
                landed_secs,
                bases,
                n as u32,
                outs,
                runners_going,
                field,
                pace,
            );
            if let Some(read) = read.filter(|r| r.go && r.contested) {
                return read.to;
            }
            return n - 1;
        }
        b -= 1;
    }
}

// ── Peg-outs (yard rules) ─────────────────────────────────────────────────────

/// The play a peg-out park makes once a fair ball is gathered: who the throw
/// goes at, where it meets him, and the call. Runners are safe touching a
/// post; off one, a throw that reaches them first is an out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PegPlay {
    /// The call.
    pub outcome: Outcome,
    /// The bag the throw is about (0-indexed; `base_count()` = the scoring
    /// post): the pegged runner's next post, or where the batter stops.
    pub base: usize,
    /// Where the ball should go: the runner where it meets him on a peg,
    /// else the bag.
    pub aim: Vec3,
    /// Whether the throw is at a runner (an attempted, successful peg).
    pub peg: bool,
}

/// A runner running bag to bag: from `from` (`None` = the plate) through
/// bag `to`, leaving `start` seconds after contact at `speed` m/s.
struct RunLeg {
    from: Option<usize>,
    to: usize,
    start: f32,
    speed: f32,
}

impl RunLeg {
    /// Metres covered `t` seconds after contact (0 before he leaves).
    fn covered(&self, t: f32) -> f32 {
        ((t - self.start) * self.speed).max(0.0)
    }

    /// Ground position `d` metres along the run.
    fn point(&self, field: &FieldSpec, d: f32) -> Vec3 {
        let mut at = self.from.map_or(Vec3::ZERO, |b| field.bag(b));
        let mut left = d;
        let first = self.from.map_or(0, |b| b + 1);
        for b in first..=self.to {
            let next = field.bag(b);
            let leg = Vec2::new(next.x - at.x, next.z - at.z).length();
            if left <= leg {
                return at.lerp(next, if leg > 0.0 { left / leg } else { 1.0 });
            }
            left -= leg;
            at = next;
        }
        at
    }
}

/// Where and when a throw from `pos`, leaving at `release` seconds after
/// contact, meets the runner on `run` — or `None` if it can't: he is on his
/// post by then (with the bang-bang margin to him), hasn't left his post
/// yet, or the throw is longer than the park's `peg_range_m`. Solved by
/// fixed-point iteration on the flight time (the runner is far slower than
/// the throw, so it settles in a few rounds).
fn peg_intercept(
    pos: Vec3,
    release: f32,
    run: &RunLeg,
    field: &FieldSpec,
    rules: &Ruleset,
) -> Option<Vec3> {
    let total = field.run_len(run.from, run.to);
    let flat = |p: Vec3| Vec2::new(p.x - pos.x, p.z - pos.z).length();
    let mut t = release;
    let mut at = run.point(field, run.covered(t).min(total));
    for _ in 0..8 {
        t = release + flat(at) / rules.pace.throw_speed;
        at = run.point(field, run.covered(t).min(total));
    }
    let d = run.covered(t);
    let safe_by = total - rules.pace.runner_margin_secs * run.speed;
    (d > 0.0 && d < safe_by && flat(at) <= rules.counts.peg_range_m).then_some(at)
}

/// The peg-out play for a fair ball gathered at `pos`, `gather_time` seconds
/// after contact. Forced runners (lead first) and the batter run for the
/// next post; the throw goes at the first one it can reach off his post — a
/// pegged forced runner is a fielder's choice, a pegged batter an out —
/// else the batter takes every post a throw there can't beat (the same race
/// as [`resolve_gathered`], since a throw at a runner on his post is no
/// out). Non-forced runners stay touching their posts. Deterministic; the
/// throw runs at the thrower's arm via `rules` ([`Ruleset::with_arm`]).
pub fn resolve_peg(
    pos: Vec3,
    gather_time: f32,
    bases: &Bases,
    runners_going: bool,
    field: &FieldSpec,
    rules: &Ruleset,
) -> PegPlay {
    let pace = &rules.pace;
    let release = gather_time + pace.throw_transfer_secs;
    let lead = lead_force(bases, field);
    // Forced runners, lead first: the one headed for bag `b` left `b - 1`.
    for b in (1..=lead).rev() {
        let run = RunLeg {
            from: Some(b - 1),
            to: b,
            start: pace.reaction_secs
                - if runners_going {
                    pace.hit_and_run_jump_secs
                } else {
                    0.0
                },
            speed: pace.runner_speed * forced_speed(bases, b),
        };
        if let Some(aim) = peg_intercept(pos, release, &run, field, rules) {
            return PegPlay {
                outcome: Outcome::FieldersChoice { out_base: b },
                base: b,
                aim,
                peg: true,
            };
        }
    }
    let batter = RunLeg {
        from: None,
        to: 0,
        start: pace.reaction_secs,
        speed: pace.runner_speed * forced_speed(bases, 0),
    };
    if let Some(aim) = peg_intercept(pos, release, &batter, field, rules) {
        return PegPlay {
            outcome: Outcome::Out(OutKind::Pegged),
            base: 0,
            aim,
            peg: true,
        };
    }
    // Nobody to peg: the batter takes the posts a throw can't beat him to.
    let throw_at =
        |p: Vec3| release + Vec2::new(p.x - pos.x, p.z - pos.z).length() / pace.throw_speed;
    let reaches = |k: usize| pace.reaction_secs + field.run_len(None, k - 1) / batter.speed;
    let mut n = 1;
    while n < field.base_count()
        && reaches(n + 1) <= throw_at(field.bag(n)) + pace.runner_margin_secs
    {
        n += 1;
    }
    // He runs for every post a throw *there* can't beat — but a throw at
    // *him* can be quicker than a throw to the post (a fielder beside the
    // fence pegs him mid-leg). The first leg he can be hit on cuts him
    // down, with the runners ahead keeping the posts he had taken.
    for j in 1..n {
        let leg = RunLeg {
            from: Some(j - 1),
            to: j,
            start: reaches(j),
            speed: batter.speed,
        };
        if let Some(aim) = peg_intercept(pos, release, &leg, field, rules) {
            return PegPlay {
                outcome: Outcome::Out(OutKind::Stretching { advanced: j as u32 }),
                base: j,
                aim,
                peg: true,
            };
        }
    }
    PegPlay {
        outcome: Outcome::Hit(n as u32),
        base: n - 1,
        aim: field.bag(n - 1),
        peg: false,
    }
}

/// An infielder's throw to first beating the batter by under this many
/// seconds is a hurried one.
pub const ERROR_HURRY_SECS: f32 = 0.15;
/// A hurried throw longer than this (metres) can sail: the deep-in-the-hole
/// plays from short and third.
pub const ERROR_THROW_M: f32 = 25.0;

/// Does an infielder's throw to first sail past the bag? Only a long throw
/// made in a hurry — `margin_secs` is how much it would have beaten the
/// batter by, `throw_m` its length. Deterministic, keyed off the race the
/// engine already ran (no dice in the rules): the realism harness measures
/// 0.44 per team-game, close to MLB's 0.50 errors of every kind (per
/// docs/BASEBALL.md, "Errors").
pub fn throw_sails(margin_secs: f32, throw_m: f32) -> bool {
    margin_secs < ERROR_HURRY_SECS && throw_m > ERROR_THROW_M
}

/// One forced runner's time to the next bag: a standing start at contact,
/// minus the hit-and-run head start when the runners broke with the windup.
/// `speed_factor` is his [`super::Runner::speed_factor`].
fn forced_runner_at(leg: f32, going: bool, speed_factor: f32, pace: &PaceTuning) -> f32 {
    pace.reaction_secs + leg / (pace.runner_speed * speed_factor)
        - if going {
            pace.hit_and_run_jump_secs
        } else {
            0.0
        }
}

/// The speed factor of the runner forced to bag `b`: the batter for first,
/// otherwise whoever is on the bag behind it.
fn forced_speed(bases: &Bases, b: usize) -> f32 {
    if b == 0 {
        bases.batter().speed_factor()
    } else {
        bases.speed_factor(b - 1)
    }
}

/// World position of base `b`, where `b == base_count()` means home plate.
fn home_or_base(b: usize, field: &FieldSpec) -> Vec3 {
    field.bag(b)
}

/// The lead base of the force chain: the batter forces first, and each
/// consecutively occupied base extends the chain one further (bases loaded
/// forces the runner at the plate, expressed as `base_count()`).
fn lead_force(bases: &Bases, field: &FieldSpec) -> usize {
    let mut lead = 0;
    for b in 0..field.base_count() {
        if lead == b && bases.is_occupied(b) {
            lead = b + 1;
        } else {
            break;
        }
    }
    lead
}

/// The race once the ball-holder throws to `target` (0-indexed;
/// `base_count()` = home plate), `throw_time` seconds after contact.
///
/// An out needs a live force at the target, an infield-range gather, and the
/// throw beating the forced runner's one-base sprint (minus the jump on a
/// hit-and-run). A force out at first retires the batter plainly; at any
/// later bag the relay to first races the batter — beat him and it's the
/// classic [`Outcome::DoublePlay`], lose and it's a
/// [`Outcome::FieldersChoice`]. No out at all concedes, and the batter takes
/// every base the throw can't beat — the same walk as [`resolve_gathered`],
/// whose behaviour this reproduces exactly for a prompt neutral throw to
/// first with empty bases. `orders` is the batting side's say (a bare
/// [`RunnerCall`] is the batter's alone): the batter's `Send` stretches for
/// one extra base against a softer race (cut down trying if it fails),
/// `Hold` pulls up a base early. On a clean hit the lead runner aboard
/// reads for one base more ([`read_extra_base`]) — or goes because he was
/// sent, or stays because he was held; a throw to that bag races him
/// ([`Outcome::ExtraBase`]), a throw anywhere else concedes it.
/// `outs` is the count before the play.
#[allow(clippy::too_many_arguments)]
pub fn resolve_thrown(
    pos: Vec3,
    throw_time: f32,
    landed_secs: f32,
    target: usize,
    bases: &Bases,
    runners_going: bool,
    outs: u32,
    orders: impl Into<RunnerOrders>,
    field: &FieldSpec,
    rules: &Ruleset,
) -> Outcome {
    let orders = orders.into();
    // Yard rules: no forces at the bags — the throw goes at a runner.
    if rules.counts.peg_outs {
        return resolve_peg(pos, throw_time, bases, runners_going, field, rules).outcome;
    }
    let throw_at = |p: Vec3| {
        throw_time
            + rules.pace.throw_transfer_secs
            + Vec2::new(p.x - pos.x, p.z - pos.z).length() / rules.pace.throw_speed
    };
    let base_pos = |b: usize| home_or_base(b, field);
    let flat_dist = |a: Vec3, b: Vec3| Vec2::new(a.x - b.x, a.z - b.z).length();

    let from_home = Vec2::new(pos.x, pos.z).length();
    let infield = from_home < INFIELD_GATHER_RADIUS * field.hit_scale;
    // The batter is the forced runner at first and never has the jump.
    let runner_clock = forced_runner_at(
        field.leg_len(target),
        target != 0 && runners_going,
        forced_speed(bases, target),
        &rules.pace,
    );
    if target <= lead_force(bases, field)
        && infield
        && runner_clock > throw_at(base_pos(target)) + rules.pace.runner_margin_secs
    {
        if target == 0 {
            // The out at first — unless a long, hurried throw sails on the
            // infielder (never on a peg, where the throw is at the runner).
            let margin = runner_clock - throw_at(base_pos(0)) - rules.pace.runner_margin_secs;
            if !rules.counts.peg_outs && throw_sails(margin, flat_dist(pos, base_pos(0))) {
                return Outcome::ThrowingError;
            }
            return Outcome::Out(if rules.counts.peg_outs {
                OutKind::Pegged
            } else {
                OutKind::Ground
            });
        }
        // Forced runner retired; the relay to first races the batter.
        let relay_arrival = throw_at(base_pos(target))
            + rules.pace.relay_transfer_secs
            + flat_dist(base_pos(target), base_pos(0)) / rules.pace.throw_speed;
        if forced_runner_at(field.leg_len(0), false, forced_speed(bases, 0), &rules.pace)
            > relay_arrival + rules.pace.runner_margin_secs
        {
            return Outcome::DoublePlay { out_base: target };
        }
        return Outcome::FieldersChoice { out_base: target };
    }

    // No out on the throw: the batter takes every base it can't beat.
    let batter_speed = rules.pace.runner_speed * forced_speed(bases, 0);
    let batter_at =
        |base: usize| rules.pace.reaction_secs + field.run_len(None, base - 1) / batter_speed;
    let safe = |base: usize| {
        field
            .base_positions
            .get(base - 1)
            .is_some_and(|bp| batter_at(base) <= throw_at(*bp) + rules.pace.runner_margin_secs)
    };
    let mut n = 1;
    while n < field.base_count() && safe(n + 1) {
        n += 1;
    }
    let hit = match orders.batter {
        // Sent for one more: a softer race (the ball is usually elsewhere),
        // but getting it wrong is an out on the bases.
        RunnerCall::Send if n < field.base_count() => {
            let stretch_to = field.base_positions[n];
            if batter_at(n + 1)
                <= throw_at(stretch_to)
                    + rules.pace.runner_margin_secs
                    + rules.pace.stretch_grace_secs
            {
                n as u32 + 1
            } else {
                return Outcome::Out(OutKind::Stretching { advanced: n as u32 });
            }
        }
        // Held up: bank the sure bases (never less than the single).
        RunnerCall::Hold => (n as u32 - 1).max(1),
        _ => n as u32,
    };
    // The lead runner's read: he goes on what he sees at the throw, and
    // only a throw to his bag can get him.
    let read = read_extra_base(
        pos,
        throw_time,
        landed_secs,
        bases,
        hit,
        outs,
        runners_going,
        field,
        &rules.pace,
    );
    // The batting side's call on him overrides his own read.
    let goes = |r: &ExtraBaseRead| match orders.lead {
        RunnerCall::Neutral => r.go,
        RunnerCall::Send => true,
        RunnerCall::Hold => false,
    };
    match read.filter(goes) {
        Some(read) => Outcome::ExtraBase {
            hit,
            runner: read.from,
            safe: target != read.to || read.beats_throw,
        },
        None => Outcome::Hit(hit),
    }
}

/// What a throw that got away from the man who made it does to the call the
/// race would have made: the out it would have been is an error with the
/// batter on first, and a hit is worth a base more (never past the last
/// bag: nobody walks home on it).
pub fn overthrown(outcome: Outcome, base_count: usize) -> Outcome {
    let last = base_count as u32;
    match outcome {
        Outcome::Out(OutKind::Ground)
        | Outcome::DoublePlay { .. }
        | Outcome::FieldersChoice { .. } => Outcome::ThrowingError,
        Outcome::Out(OutKind::Stretching { advanced }) => Outcome::Hit((advanced + 1).min(last)),
        Outcome::Hit(n) => Outcome::Hit((n + 1).min(last)),
        Outcome::ExtraBase { hit, runner, .. } => Outcome::ExtraBase {
            hit,
            runner,
            safe: true,
        },
        other => other,
    }
}

/// The batting side's runner call from its held aim during a live ball:
/// stick down sends the batter for the extra base (matching the send-the-
/// runner steal convention), stick up holds him a base early.
pub fn runner_call_from_aim(aim: Vec2) -> RunnerCall {
    if aim.y < -0.7 {
        RunnerCall::Send
    } else if aim.y > 0.7 {
        RunnerCall::Hold
    } else {
        RunnerCall::Neutral
    }
}

/// The base a held defensive aim selects for a manual throw — the base
/// (home = `base_count()`) whose on-screen direction from the plate best
/// matches the stick. Screen right is world −X and screen up is +Z (the
/// behind-home camera), so the diamond reads naturally: right = first,
/// up = second on a three-base diamond, left = third, down = home. `None`
/// when the stick is too centred or points nowhere near a base.
pub fn aimed_base(aim: Vec2, field: &FieldSpec) -> Option<usize> {
    if aim.length() < AIM_DEADZONE {
        return None;
    }
    let dir = Vec2::new(super::aim_to_world_x(aim.x), aim.y).normalize(); // aim → world (x, z)
    let mut best: Option<(usize, f32)> = None;
    let mut consider = |b: usize, world: Vec2| {
        let Some(bd) = world.try_normalize() else {
            return;
        };
        let dot = dir.dot(bd);
        if dot > best.map_or(0.3, |(_, d)| d) {
            best = Some((b, dot));
        }
    };
    for (b, p) in field.base_positions.iter().enumerate() {
        consider(b, Vec2::new(p.x, p.z));
    }
    consider(field.base_count(), Vec2::new(0.0, -1.0)); // home reads as "down"
    best.map(|(b, _)| b)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "resolve.test.rs"]
mod tests;
