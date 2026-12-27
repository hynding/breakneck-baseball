//! The umpire: every place a rule result becomes a scoreboard change and an
//! announcement.
//!
//! These calls all need the same four things — what the call changes
//! ([`ScoreBoard`], [`Bases`]), the [`Ruleset`] it is judged against, and the
//! [`PlayBanner`] writer it is announced through. Threading that quartet
//! through each call by hand meant a six- and seven-parameter signature per
//! rule result, with the *interesting* argument (which call was made) buried
//! among four that never vary within a system. [`Umpire`] borrows the quartet
//! once, so each method takes only what actually distinguishes it.
//!
//! Every scoring path in `flow` runs through here, which is also what keeps
//! the layer invariant honest: `fx`, `fielding`, and `runner` report, and
//! only `flow` applies rules (see `CLAUDE.md`).

use bevy::prelude::*;

use crate::game::ScoreBoard;
use crate::game::rules::{
    self, BallCall, Bases, LiveOut, LiveResult, OutKind, Outcome, StealResult, StrikeCall,
};
use crate::game::variant::Ruleset;

use super::{BannerTone, Play, PlayBanner};

/// A borrow of everything a rule result needs to be applied and announced.
///
/// Built per system from its resources and passed down; the lifetimes are the
/// borrow of the caller's `ResMut`s (`'a`) and the event writer's own world
/// borrow (`'w`).
pub(super) struct Umpire<'a, 'w> {
    score: &'a mut ScoreBoard,
    bases: &'a mut Bases,
    rules: &'a Ruleset,
    banner: &'a mut MessageWriter<'w, PlayBanner>,
}

impl<'a, 'w> Umpire<'a, 'w> {
    pub(super) fn new(
        score: &'a mut ScoreBoard,
        bases: &'a mut Bases,
        rules: &'a Ruleset,
        banner: &'a mut MessageWriter<'w, PlayBanner>,
    ) -> Self {
        Self {
            score,
            bases,
            rules,
            banner,
        }
    }

    /// Announce a call. Private so every banner this module sends is one of
    /// the rule results below — a call is never announced without the
    /// scoreboard change that earned it.
    fn announce(&mut self, text: impl Into<String>, tone: BannerTone) {
        self.banner.write(PlayBanner::new(text, tone));
    }

    /// The out count to show once an out has been applied over `before`
    /// outs: the new count, or the whole side when that out just ended the
    /// half (the rules zero the count as they change sides).
    fn outs_after(&self, before: u32) -> u32 {
        if self.score.outs > before {
            self.score.outs
        } else {
            self.rules.counts.outs_per_half
        }
    }

    /// Announce an out: the banner swaps to the out count ("OUT 2") partway
    /// through its beat — the reference's "OUT #n" (TODO 104). `before` is
    /// the out count when the call began.
    fn announce_out(&mut self, text: impl Into<String>, tone: BannerTone, before: u32) {
        let line = format!("OUT {}", self.outs_after(before));
        self.banner
            .write(PlayBanner::new(text, tone).with_follow_up(line));
    }

    /// Announce a call that scored: the banner swaps to the new score
    /// partway through its beat (TODO 104).
    fn announce_scoring(&mut self, text: impl Into<String>, tone: BannerTone) {
        let line = format!(
            "{} {}  -  {} {}",
            crate::game::Team::Away.label(),
            self.score.away_runs,
            crate::game::Team::Home.label(),
            self.score.home_runs
        );
        self.banner
            .write(PlayBanner::new(text, tone).with_follow_up(line));
    }

    /// Whether `base` is occupied. The umpire holds the only borrow of
    /// [`Bases`] while it is making calls, so reads that inform a call go
    /// through here rather than forcing the caller to keep a second one.
    pub(super) fn bases_occupied(&self, base: usize) -> bool {
        self.bases.is_occupied(base)
    }

    /// Whether anyone is on base.
    pub(super) fn runners_aboard(&self) -> bool {
        (0..self.bases.count()).any(|b| self.bases.is_occupied(b))
    }

    /// Records a taken ball. Returns whether it was ball four (a dead-ball
    /// walk, which pre-empts any steal attempt).
    pub(super) fn add_ball(&mut self) -> bool {
        let runs_before = self.score.away_runs + self.score.home_runs;
        match rules::call_ball(self.score, self.bases, self.rules) {
            BallCall::Walk { .. } => {
                // Good, not Epic: Epic is the home-run tier (gold banner + the
                // triumphant stinger) and a free pass was reading identical to
                // a ball over the fence (TODO 68).
                let forced_in = self.score.away_runs + self.score.home_runs - runs_before;
                if forced_in > 0 {
                    // Bases loaded: the walk forces a run home, and every
                    // other scoring call says so.
                    self.announce_scoring(format!("WALK  +{forced_in}"), BannerTone::Good);
                } else {
                    self.announce("WALK", BannerTone::Good);
                }
                true
            }
            BallCall::Ball => {
                self.announce("BALL", BannerTone::Info);
                false
            }
        }
    }

    pub(super) fn add_strike(&mut self, swinging: bool, dropped_third: bool) -> StrikeCall {
        let before = self.score.outs;
        let call = rules::call_strike(self.score, self.bases, self.rules, dropped_third);
        match call {
            StrikeCall::DroppedThird => self.announce("DROPPED 3RD STRIKE!", BannerTone::Good),
            StrikeCall::Strikeout => self.announce_out("STRIKEOUT!", BannerTone::Bad, before),
            StrikeCall::Strike if swinging => self.announce("SWING & MISS", BannerTone::Info),
            StrikeCall::Strike => self.announce("STRIKE", BannerTone::Info),
        }
        call
    }

    /// Resolves a sent runner once the catcher has the ball: the runner's
    /// jump and lead against the delivery, the catcher's transfer on where
    /// the pitch crossed, and his throw (`rules::steal_race`).
    pub(super) fn resolve_steal(&mut self, play: &Play) {
        let attempt = Self::steal_attempt(play);
        let before = self.score.outs;
        let runner = rules::steal_candidate(self.bases);
        match rules::attempt_steal(self.score, self.bases, self.rules, &attempt) {
            StealResult::Stolen { base } => {
                self.banner.write(
                    PlayBanner::new("STOLEN BASE!", BannerTone::Good)
                        .with_follow_up(format!("SAFE AT {}", rules::base_name(base))),
                );
            }
            StealResult::Caught => {
                let bag = rules::base_name(runner.map_or(1, |r| r + 1));
                self.announce_out(format!("CAUGHT STEALING {bag}"), BannerTone::Bad, before);
            }
            StealResult::NoRunner => {}
        }
    }

    /// Calls a pickoff throw at the tag: the runner on `runner` was decided
    /// `safe` (back in ahead of the ball) or out as the throw left the
    /// pitcher's hand. Returns whether he was retired.
    pub(super) fn call_pickoff(&mut self, runner: usize, safe: bool) -> bool {
        let bag = rules::base_name(runner);
        if safe {
            self.announce(format!("SAFE AT {bag}"), BannerTone::Info);
            return false;
        }
        let before = self.score.outs;
        rules::retire_runner(self.score, self.bases, self.rules, runner);
        self.announce_out(format!("PICKED OFF AT {bag}!"), BannerTone::Bad, before);
        true
    }

    /// Whether the runner sent on this pitch beats the catcher's throw —
    /// the race [`Self::resolve_steal`] will apply at the tag, asked as the
    /// throw starts (`None`: nobody is in a position to steal).
    pub(super) fn steal_preview(&self, play: &Play) -> Option<(usize, bool)> {
        let runner = rules::steal_candidate(self.bases)?;
        let safe = rules::steal_would_succeed(self.bases, &Self::steal_attempt(play))?;
        Some((runner, safe))
    }

    fn steal_attempt(play: &Play) -> rules::StealAttempt {
        rules::StealAttempt {
            kind: play.pitch.kind.unwrap_or(rules::PitchKind::Fastball),
            crossing: play.pitch.crossing,
            break_fraction: play.duel.break_fraction,
            lead_m: play.duel.jump_lead_m,
            catcher_arm: play.duel.catcher_arm,
        }
    }

    /// A batted ball that reached base: `hit_bases` bases for the batter,
    /// runners advancing (`jump` = they were already going).
    ///
    /// A game-ending hit (not a home run) is cut to the bases it took to score
    /// the winning run, and runs behind that one don't count (OBR 7.01(g),
    /// 9.06(f); per docs/BASEBALL.md, "Walk-offs"): bottom of the last, tied,
    /// runners on 2nd and 3rd, a ball in the gap is a 1-run single.
    fn hit(&mut self, hit_bases: u32, label: &str, tone: BannerTone, jump: bool) {
        let in_park = hit_bases <= self.bases.count() as u32;
        let walk_off = rules::walk_off_needed(self.score, self.rules).filter(|_| in_park);
        let home_before = self.score.home_runs;
        let credited = walk_off.map_or(hit_bases, |needed| {
            rules::walk_off_hit_bases(self.bases, hit_bases, jump, needed)
        });
        let label = if credited != hit_bases && label == hit_label(hit_bases) {
            hit_label(credited)
        } else {
            label.to_string()
        };
        let mut runs = rules::apply_hit(self.score, self.bases, credited, jump);
        if let Some(needed) = walk_off {
            runs -= rules::cap_walk_off_runs(self.score, needed, home_before);
        }
        if runs > 0 {
            self.announce_scoring(format!("{label}  +{runs}"), tone);
        } else {
            self.announce(label, tone);
        }
    }

    /// Applies a decided [`Outcome`] and announces it. `bunted` names a
    /// ground out that moved the runners up a sacrifice.
    pub(super) fn resolve_contact(&mut self, outcome: Outcome, runners_going: bool, bunted: bool) {
        // Any play but a home run stops counting at the winning run
        // (`hit` handles the hits; this catches extra bases, sac flies...).
        let walk_off =
            rules::walk_off_needed(self.score, self.rules).filter(|_| outcome != Outcome::HomeRun);
        let home_before = self.score.home_runs;
        self.resolve_contact_inner(outcome, runners_going, bunted);
        if let Some(needed) = walk_off {
            let _ = rules::cap_walk_off_runs(self.score, needed, home_before);
        }
    }

    fn resolve_contact_inner(&mut self, outcome: Outcome, runners_going: bool, bunted: bool) {
        let before = self.score.outs;
        let aboard = (0..self.bases.count()).any(|b| self.bases.is_occupied(b));
        match outcome {
            Outcome::Foul => {
                rules::foul(self.score, self.rules);
                self.announce("FOUL", BannerTone::Info);
            }
            Outcome::Out(kind) => {
                let play = rules::apply_batted_out(
                    self.score,
                    self.bases,
                    self.rules,
                    kind,
                    runners_going,
                );
                let base_text = if play.doubled_off {
                    "DOUBLED OFF!"
                } else if play.thrown_out_home {
                    "OUT AT THE PLATE!"
                } else if play.runs > 0 && matches!(kind, OutKind::Fly { .. }) {
                    "SAC FLY"
                } else if bunted
                    && aboard
                    && kind == OutKind::Ground
                    && self.score.outs == before + 1
                {
                    // The out at first bought the runners a base.
                    "SAC BUNT"
                } else {
                    match kind {
                        OutKind::Ground => "GROUND OUT",
                        OutKind::Fly { .. } => "FLY OUT",
                        OutKind::Pop => "POP OUT",
                        OutKind::FoulPop => "FOUL POP OUT",
                        OutKind::Pegged => "PEGGED!",
                        // In the yard, cut down rounding a post = hit by the ball.
                        OutKind::Stretching { .. } if self.rules.counts.peg_outs => "PEGGED!",
                        OutKind::Stretching { .. } => "OUT STRETCHING!",
                    }
                };
                if play.runs > 0 {
                    self.announce_scoring(format!("{base_text}  +{}", play.runs), BannerTone::Bad);
                } else {
                    self.announce_out(base_text, BannerTone::Bad, before);
                }
            }
            Outcome::DoublePlay { out_base } => {
                let play = rules::apply_double_play(self.score, self.bases, self.rules, out_base);
                // With two away the force at the lead base ends the half:
                // one out was made, so it is a force out, not a double play.
                let label = if play.outs == 2 {
                    "DOUBLE PLAY!"
                } else {
                    "FORCE OUT"
                };
                if play.runs > 0 {
                    self.announce_scoring(format!("{label}  +{}", play.runs), BannerTone::Bad);
                } else {
                    self.announce_out(label, BannerTone::Bad, before);
                }
            }
            Outcome::FieldersChoice { out_base } => {
                let play =
                    rules::apply_fielders_choice(self.score, self.bases, self.rules, out_base);
                // In the yard the lead runner was hit with the ball.
                // A fielder's choice puts the batter on first. When the
                // force is the third out he never gets there: a force out.
                let label = if self.rules.counts.peg_outs {
                    "PEGGED!"
                } else if before + 1 >= self.rules.counts.outs_per_half {
                    "FORCE OUT"
                } else {
                    "FIELDER'S CHOICE"
                };
                if play.runs > 0 {
                    self.announce_scoring(format!("{label}  +{}", play.runs), BannerTone::Bad);
                } else {
                    self.announce_out(label, BannerTone::Bad, before);
                }
            }
            Outcome::Hit(n) => {
                self.hit(n, &hit_label(n), BannerTone::Good, runners_going);
            }
            Outcome::ExtraBase { hit, runner, safe } => {
                let to = runner + hit as usize + 1;
                let home = to >= self.bases.count();
                let (runs, _) =
                    rules::apply_extra_base(self.score, self.bases, self.rules, hit, runner, safe);
                let label = hit_label(hit);
                if safe {
                    let text = if home {
                        format!("{label}, HE SCORES!")
                    } else {
                        format!("{label}, TAKES THE EXTRA BASE!")
                    };
                    if runs > 0 {
                        self.announce_scoring(format!("{text}  +{runs}"), BannerTone::Good);
                    } else {
                        self.announce(text, BannerTone::Good);
                    }
                } else {
                    let text = if home {
                        format!("{label}, OUT AT THE PLATE!")
                    } else {
                        format!("{label}, CUT DOWN AT {}!", base_name(to))
                    };
                    if runs > 0 {
                        self.announce_scoring(format!("{text}  +{runs}"), BannerTone::Bad);
                    } else {
                        self.announce_out(text, BannerTone::Bad, before);
                    }
                }
            }
            Outcome::ThrowingError => {
                self.hit(1, "ERROR!", BannerTone::Good, runners_going);
            }
            // A home run is worth one more base than the field has.
            Outcome::HomeRun => {
                let bases_worth = self.bases.count() as u32 + 1;
                self.hit(bases_worth, "HOME RUN!", BannerTone::Epic, runners_going);
            }
        }
    }

    /// Applies a live play ([`rules::LiveRun`]) and announces it.
    pub(super) fn call_live(&mut self, result: &LiveResult, bunted: bool) {
        let before = self.score.outs;
        let home_before = self.score.home_runs;
        let aboard = self.runners_aboard();
        let walk_off = rules::walk_off_needed(self.score, self.rules);
        rules::apply_live(self.score, self.bases, self.rules, result);
        let extra = walk_off.map_or(0, |needed| {
            rules::cap_walk_off_runs(self.score, needed, home_before)
        });
        let runs = result.runs - extra;
        let label = self.live_label(result, aboard && bunted, before);
        let tone = if result.outs > 0 {
            BannerTone::Bad
        } else {
            BannerTone::Good
        };
        match (runs, result.outs) {
            (0, 0) => self.announce(label, tone),
            (0, _) => self.announce_out(label, tone, before),
            _ => self.announce_scoring(format!("{label}  +{runs}"), tone),
        }
    }

    fn live_label(&self, result: &LiveResult, sacrifice: bool, before: u32) -> String {
        let bag = |station: usize| rules::base_name(station.saturating_sub(1));
        let hit = if result.error {
            "ERROR".to_string()
        } else if result.batter > self.bases.count() {
            "INSIDE THE PARK!".to_string()
        } else {
            hit_label(result.batter.max(1) as u32)
        };
        match (result.outs, result.batter_out, result.runner_out) {
            (0, ..) => hit,
            (2, ..) => "DOUBLE PLAY!".to_string(),
            (3.., ..) => "TRIPLE PLAY!".to_string(),
            (_, Some(LiveOut::Caught), _) if result.runs > 0 => "SAC FLY".to_string(),
            (_, Some(LiveOut::Caught), _) => "FLY OUT".to_string(),
            (_, Some(_), _) if result.batter > 0 => "OUT STRETCHING!".to_string(),
            (_, Some(LiveOut::Tag), _) => "TAGGED OUT!".to_string(),
            (_, Some(_), _) if sacrifice && before + 1 < self.rules.counts.outs_per_half => {
                "SAC BUNT".to_string()
            }
            (_, Some(_), _) => "GROUND OUT".to_string(),
            (_, None, Some((_, LiveOut::Force)))
                if before + 1 >= self.rules.counts.outs_per_half =>
            {
                "FORCE OUT".to_string()
            }
            (_, None, Some((_, LiveOut::Force))) => "FIELDER'S CHOICE".to_string(),
            (_, None, Some((station, _))) => format!("{hit}, OUT AT {}!", bag(station)),
            (_, None, None) => "OUT".to_string(),
        }
    }

    /// The defense puts the batter on: first base, forced runners move.
    pub(super) fn intentional_walk(&mut self) {
        let runs = rules::intentional_walk(self.score, self.bases);
        if runs > 0 {
            self.announce_scoring(format!("INTENTIONAL WALK  +{runs}"), BannerTone::Good);
        } else {
            self.announce("INTENTIONAL WALK", BannerTone::Info);
        }
    }

    /// Dead ball: the batter takes first and forced runners move. Returns
    /// whether any run scored (an Epic banner, not merely Good).
    pub(super) fn hit_by_pitch(&mut self) {
        let runs = rules::hit_by_pitch(self.score, self.bases);
        if runs > 0 {
            self.announce_scoring("HIT BY PITCH", BannerTone::Epic);
        } else {
            self.announce("HIT BY PITCH", BannerTone::Good);
        }
    }

    /// The pitch got by the catcher with runners aboard: everyone moves up
    /// a base. Called after the pitch's own ball/strike call, so its banner
    /// is the one that shows.
    pub(super) fn wild_pitch(&mut self) {
        let runs = rules::wild_pitch(self.score, self.bases);
        if runs > 0 {
            self.announce_scoring("WILD PITCH", BannerTone::Good);
        } else {
            self.announce("WILD PITCH", BannerTone::Good);
        }
    }

    /// A foul tip: the bat nicks the pitch and the catcher holds it. Unlike a
    /// foul ball it is an ordinary strike — strike three included (OBR
    /// "Foul Tip", 5.09(a)(2); per docs/BASEBALL.md). Before two strikes it
    /// reads FOUL and the at-bat goes on; on two strikes it is a strikeout
    /// (caught, so never a dropped third). Returns the strike call.
    pub(super) fn foul_tip(&mut self) -> StrikeCall {
        if rules::foul_tip_is_strike_three(self.score, self.rules) {
            return self.add_strike(true, false);
        }
        rules::foul(self.score, self.rules);
        self.announce("FOUL", BannerTone::Info);
        StrikeCall::Strike
    }
}

/// The banner name of a clean hit worth `n` bases.
fn hit_label(n: u32) -> String {
    match n {
        1 => "SINGLE".to_string(),
        2 => "DOUBLE".to_string(),
        3 => "TRIPLE".to_string(),
        n => format!("{n} BASES!"),
    }
}

/// The banner name of 0-indexed bag `base`.
fn base_name(base: usize) -> String {
    match base {
        0 => "FIRST".to_string(),
        1 => "SECOND".to_string(),
        2 => "THIRD".to_string(),
        b => format!("BASE {}", b + 1),
    }
}

#[cfg(test)]
#[path = "umpire.test.rs"]
mod tests;
