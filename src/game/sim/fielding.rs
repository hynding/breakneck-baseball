//! Fielder simulation — the defense actually plays the ball. On contact the
//! whole defense reacts: the fielder who can reach the ball soonest chases it
//! (re-planning its intercept every frame as drag and Magnus bend the
//! flight), the free fielders sprint to cover the bases, and the next-best
//! chaser backs the play up. Once the ball is gathered the holder throws for
//! the most reasonable out — or wherever the human defense aims (hold a
//! direction for a base, press action) during the hold window.
//!
//! It never touches the score or bases — every physical milestone is reported
//! as a [`LiveBallEvent`], and flow plus the pure race rules turn those
//! reports into the call. All movement flows through `MoveIntent`, the same
//! seam a future player-controlled fielder will write.

use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use crate::game::animation::{AnimClip, MoveIntent, Playing};
use crate::game::ball::{BALL_DRAG_FACTOR, Baseball, InFlight, MAGNUS_FACTOR};
use crate::game::flow::{BallInPlayEvent, DuelThrowKind, LiveBallEvent, Phase, Play};
use crate::game::input::{Controllers, Intents, TeamIntent};
use crate::game::player::{CatcherRole, Fielder, Pitcher};
use crate::game::roster::{Ratings, Rosters};
use crate::game::rules;
use crate::game::settings::{FieldingControl, Settings, fielding_for};
use crate::game::variant::{FieldSpec, PaceTuning, Ruleset};
use crate::game::{GameState, ScoreBoard};

mod live;
mod manual;

pub(crate) use live::BallHands;
pub use manual::ThrowCharge;
use manual::{Charge, DefenseHands, Lunge, Reach};

/// Jog speed returning to position — chase speed itself now lives at
/// `Ruleset.pace.fielder_speed` (was `rules::FIELDER_SPEED`).
const RETURN_SPEED: f32 = 4.0;
/// The longest a fielder takes to get back to his spot after a play: one
/// further away than a jog covers in this time runs.
const RETURN_SECS: f32 = 3.0;
/// Horizontal distance that counts as "on the ball".
const REACH: f32 = 0.9;
/// Ball height below which a descending ball is catchable / has bounced.
const CATCH_HEIGHT: f32 = 2.4;
const BOUNCE_HEIGHT: f32 = 0.25;
/// A throw that sails ([`rules::Outcome::ThrowingError`]) is aimed this far
/// past the bag and this high, so it clears the first baseman's reach.
const SAIL_PAST_M: f32 = 3.0;
const SAIL_HIGH_M: f32 = 3.4;
/// Horizontal speed of a cosmetic lob throw.
const THROW_SPEED: f32 = 16.0;
/// How long the holder waits for a manual throw before making the smart one.
/// Live gameplay reads this off `Ruleset.pace.auto_throw_delay_secs`; this
/// const only remains as `PaceTuning::default()`'s source of truth.
pub(crate) const AUTO_THROW_DELAY: f32 = 0.6;
/// How far beyond the landing spot the backup fielder stations itself.
const BACKUP_DEPTH: f32 = 6.0;
/// A fielder who has to go back more than this (further from the plate than
/// he starts) on a ball is "going back" for it, and gives way to one coming
/// in (per docs/BASEBALL.md, "Who takes the ball").
const GOING_BACK_M: f32 = 3.0;
/// The head start a fielder coming in gets over one going back when they
/// race for the same ball: the man coming in calls him off unless the one
/// going back would be there this much sooner.
const CALL_OFF_SECS: f32 = 0.75;
/// Once the ball is rolling, a free fielder it comes to (within
/// [`HANDOFF_AT_FEET_M`]) takes it over from the chaser when he can get his
/// glove on it at least this much sooner — the ball that gets by the chaser
/// and rolls to the man backing him up is his. Only a ball at his feet:
/// nobody comes across the field to take a ball off the man playing it.
const HANDOFF_SECS: f32 = 0.5;
const HANDOFF_AT_FEET_M: f32 = 3.0;
/// How long a fielder on a bag (or with the ball) stays put when the play
/// is over, before he jogs back to his spot: he does not turn and run the
/// instant the ball is in his glove.
const BAG_HOLD_SECS: f32 = 1.0;
/// How far behind a bag its backup man sets up, on the line the throw will
/// come in on (per docs/BASEBALL.md, "Backing up and the pitcher's job").
const BAG_BACKUP_DEPTH: f32 = 9.0;
/// How far the pitcher comes off the rubber on a ball in play. Short on
/// purpose: he is back on the rubber before the next batter is set.
const PITCHER_BREAK: f32 = 7.0;
/// How far inside the wall an aerial intercept is allowed to plan.
const INTERCEPT_FENCE_MARGIN: f32 = 2.0;
/// Ground chases may go nearly to the wall pad to dig a ball out.
const GROUND_FENCE_MARGIN: f32 = 0.6;

/// A fielder's scouting grades, stamped from the fielding team's roster
/// card for his spot ([`stamp_fielder_grades`]): his range sets his chase
/// speed and his arm the speed of every throw race he starts. A fielder
/// without one plays as a league-average 50.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FielderGrades(pub Ratings);

/// The fielder a human defense is playing the ball with right now — the
/// chaser, then the man holding it — or `None` when no human fields this
/// live ball (a CPU defense, [`FieldingControl::Auto`], or no live ball).
/// Rewritten every frame at the end of the fielding chain; the control ring
/// and the Coach read it (a fielder a person is steering is theirs to run,
/// not the automatic route's).
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlledFielder(pub Option<Entity>);

/// The fielding control the defense is playing with this frame.
fn defense_control(
    score: &ScoreBoard,
    controllers: &Controllers,
    settings: Option<&Settings>,
) -> FieldingControl {
    fielding_for(score.fielding_team(), controllers, settings)
}

/// The grades of `fielder` (average when unstamped).
fn grades_of(grades: &Query<&FielderGrades>, fielder: Entity) -> Ratings {
    grades.get(fielder).map_or(Ratings::AVERAGE, |g| g.0)
}

/// `fielder`'s chase speed: the league pace at his range.
fn chase_speed(grades: &Query<&FielderGrades>, fielder: Entity, pace: &PaceTuning) -> f32 {
    pace.fielder_speed * grades_of(grades, fielder).range_factor()
}

/// Keeps every fielder's [`FielderGrades`] in step with whoever plays his
/// spot: the fielding team flips each half-inning and the bench can sub in
/// between plays. Writes only on a change.
fn stamp_fielder_grades(
    rosters: Option<Res<Rosters>>,
    score: Res<ScoreBoard>,
    fielders: Query<(Entity, &Fielder, Option<&FielderGrades>)>,
    mut commands: Commands,
) {
    let Some(rosters) = rosters else {
        return;
    };
    let team = rosters.team(score.fielding_team());
    for (entity, fielder, stamped) in &fielders {
        let ratings = team.fielding(Some(fielder.index)).ratings;
        if stamped.is_none_or(|g| g.0 != ratings) {
            commands.entity(entity).insert(FielderGrades(ratings));
        }
    }
}

/// Choreography state for the current live ball.
#[derive(Resource, Default)]
pub(crate) struct ActivePlay {
    state: PlayState,
    /// Base index (`base_count()` = home) → the fielder sent to cover it.
    cover: Vec<(usize, Entity)>,
    /// The fielder with the ball in his glove — set by a catch, a gather, or
    /// a received throw, cleared the moment it leaves his hand. While set,
    /// [`carry_possessed_ball`] keeps the ball with him so a dead ball never
    /// lies on the grass where it was fielded.
    possessor: Option<Entity>,
    /// When the live ball first touched down, on the contact clock — a
    /// runner holding halfway on a ball in the air goes from there once it
    /// drops (`rules::read_extra_base`). Cleared on every new contact.
    landed_at: Option<f32>,
    /// Fielders who were on a bag or had the ball when the play ended, and
    /// when they leave for their spots ([`release_bag_men`]).
    held: Vec<Entity>,
    release_at: Option<f32>,
    /// The fielder off his feet for the ball, until he is up again.
    lunge: Option<Lunge>,
    /// The throw a player is winding up ([`FieldingControl::Manual`]).
    charge: Option<Charge>,
    /// The holder is a player's to run ([`manual::holds_manually`]).
    by_hand: bool,
    /// On a live play, the ball has been thrown: whoever has it now took it
    /// off a throw, set to throw again.
    relayed: bool,
}

impl ActivePlay {
    /// When `man` is on his feet again after a dive or a leap (0 when he
    /// already is).
    fn up_at(&self, man: Entity) -> f32 {
        self.lunge
            .filter(|l| l.man == man)
            .map_or(0.0, |l| l.up_at())
    }

    /// What `man`'s glove covers this frame.
    fn reach_of(&self, man: Entity, now: f32) -> Reach {
        self.lunge
            .filter(|l| l.man == man)
            .map_or(Reach::STANDING, |l| l.reach(now))
    }

    /// A new ball, or none: nobody is down and no throw is wound up.
    fn clear_hands(&mut self) {
        self.lunge = None;
        self.charge = None;
        self.by_hand = false;
        self.relayed = false;
    }

    /// Whether a fielder has the ball with a throw to choose (not the tag-up
    /// throw home, which goes on its own).
    pub(crate) fn throw_is_open(&self) -> bool {
        matches!(
            self.state,
            PlayState::Holding {
                tag_throw: false,
                ..
            }
        )
    }

    /// Whether a player fielding by hand has the ball: no auto-throw is due.
    pub(crate) fn held_by_hand(&self) -> bool {
        self.by_hand && matches!(self.state, PlayState::Holding { .. })
    }

    // Read-only observer seams (the Coach and the debug panel read these;
    // nothing outside this module may steer the play through them).

    /// The fielder holding the ball, if any (between a catch, gather or
    /// received throw and the ball leaving his hand).
    pub(crate) fn possessor(&self) -> Option<Entity> {
        self.possessor
    }

    /// When the live ball first touched down, on the contact clock (the
    /// fair/foul call point), if it has this play.
    pub(crate) fn landed_at(&self) -> Option<f32> {
        self.landed_at
    }

    /// The fielder currently assigned to chase the live ball, if any.
    pub(crate) fn chaser(&self) -> Option<Entity> {
        match self.state {
            PlayState::Chasing { chaser, .. } => Some(chaser),
            _ => None,
        }
    }

    /// The standing cover assignments: (base index, fielder), where base ==
    /// `base_count()` means home plate.
    pub(crate) fn covers(&self) -> &[(usize, Entity)] {
        &self.cover
    }

    /// `Time::elapsed_secs` at which the current holder gathered the ball
    /// (or got up with it), while one is deciding a throw.
    pub(crate) fn holding_since(&self) -> Option<f32> {
        match self.state {
            PlayState::Holding {
                held_at, holder, ..
            } => Some(held_at.max(self.up_at(holder))),
            // On its way to the cutoff man: still the defense's to throw.
            PlayState::Relayed { arrive_at, .. } => Some(arrive_at),
            _ => None,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum PlayState {
    #[default]
    Idle,
    /// `chaser` is playing the ball; `bounced` once it has touched grass.
    Chasing {
        chaser: Entity,
        bounced: bool,
    },
    /// `holder` has the ball and may throw: manually (defense aims a base and
    /// presses action) until `held_at + AUTO_THROW_DELAY`, then automatically
    /// for the most reasonable out. `race_time` is the gather instant on the
    /// contact clock — the backdated time an auto-throw resolves with.
    Holding {
        holder: Entity,
        held_at: f32,
        race_time: f32,
        /// A caught fly with the runner on third tagging: the throw goes
        /// home after the transfer, no choice to make (the call is decided).
        tag_throw: bool,
    },
    /// The ball has been thrown and is on its way to `catcher`. When the
    /// throw started a double play, `relay_to` is the bag the receiver fires
    /// on to (the visible 6-4-3) — pure choreography, the call is made.
    Thrown {
        catcher: Entity,
        relay_to: Option<usize>,
    },
    /// Thrown in to the cutoff man `to`, who has it at `arrive_at` and then
    /// holds it himself — the play is still on.
    Relayed {
        to: Entity,
        arrive_at: f32,
    },
    Done,
}

/// A lobbed velocity from `from` to `to` under gravity.
fn lob_velocity(from: Vec3, to: Vec3) -> Vec3 {
    let flat = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
    let d = flat.length().max(0.1);
    lob_velocity_in(from, to, (d / THROW_SPEED).clamp(0.4, 1.2))
}

/// A lobbed velocity that gets from `from` to `to` in `t` seconds.
fn lob_velocity_in(from: Vec3, to: Vec3, t: f32) -> Vec3 {
    let flat = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
    let vy = 0.5 * rules::GRAVITY * t + (to.y - from.y) / t;
    flat / t + Vec3::Y * vy
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// Caps a target `margin` metres inside the wall (the spec fence via
/// [`rules::fence_at`]) so nobody plans a route through it, then out of any
/// park zone a fielder can't stand in (a house, a hedge, the fenced yard —
/// [`crate::game::park::keep_fielder_out`]).
fn cap_inside_fence(target: Vec3, field: &FieldSpec, margin: f32) -> Vec3 {
    let flat = Vec2::new(target.x, target.z);
    let max = rules::fence_at(target, field) - margin;
    let capped = if flat.length() > max {
        let capped = flat.normalize_or_zero() * max;
        Vec3::new(capped.x, 0.0, capped.y)
    } else {
        target
    };
    crate::game::park::keep_fielder_out(&field.zones, capped, margin)
}

/// [`cap_inside_fence`] for the chaser running down a loose ball: he may
/// hop a fence that only bars fielders from *standing* there (the yard's
/// pickets) to fetch it, but still not run through a house.
fn cap_loose_ball(target: Vec3, field: &FieldSpec, margin: f32) -> Vec3 {
    let flat = Vec2::new(target.x, target.z);
    let max = rules::fence_at(target, field) - margin;
    let capped = if flat.length() > max {
        let capped = flat.normalize_or_zero() * max;
        Vec3::new(capped.x, 0.0, capped.y)
    } else {
        target
    };
    if field.zones.iter().all(|z| !z.solid) {
        return capped;
    }
    let walls: Vec<_> = field.zones.iter().filter(|z| z.solid).cloned().collect();
    crate::game::park::keep_fielder_out(&walls, capped, margin)
}

/// The handicap a fielder racing for a ball at `to` from `from` carries when
/// he has to go back for it: the man coming in has the better view and
/// calls him off, so an infielder drifting out does not take a ball from
/// the centre fielder charging in on it (per docs/BASEBALL.md, "Who takes
/// the ball").
fn call_off_penalty(from: Vec3, to: Vec3) -> f32 {
    let depth = |p: Vec3| Vec2::new(p.x, p.z).length();
    if depth(to) - depth(from) > GOING_BACK_M {
        CALL_OFF_SECS
    } else {
        0.0
    }
}

/// World position of covered base `base` (`base_count()` = home plate).
fn cover_pos(field: &FieldSpec, base: usize) -> Vec3 {
    field.bag(base)
}

/// Where the fielder covering `base` stands: on the bag, or as near it as a
/// park's no-fielder zones allow (the yard's posts sit inside its fence).
fn cover_spot(field: &FieldSpec, base: usize) -> Vec3 {
    crate::game::park::keep_fielder_out(&field.zones, cover_pos(field, base), GROUND_FENCE_MARGIN)
}

/// The bags worth backing up, most likely throw first: a grounder is thrown
/// to first, a ball hit to the outfield comes back in to second or third
/// (per docs/BASEBALL.md, "Backing up and the pitcher's job").
fn backup_order(grounder: bool) -> [usize; 3] {
    if grounder { [0, 1, 2] } else { [1, 2, 0] }
}

/// Where the man backing up `base` stands for a throw that starts at `from`:
/// straight behind the bag on the throw's line, so a ball that gets past the
/// glove comes to him.
fn bag_backup_spot(field: &FieldSpec, base: usize, from: Vec3) -> Vec3 {
    let bag = cover_pos(field, base);
    let line = Vec3::new(bag.x - from.x, 0.0, bag.z - from.z).normalize_or_zero();
    let spot = cap_inside_fence(bag + line * BAG_BACKUP_DEPTH, field, INTERCEPT_FENCE_MARGIN);
    crate::game::park::keep_fielder_out(&field.zones, spot, GROUND_FENCE_MARGIN)
}

/// Where the pitcher goes when the ball is put in play, from his `rubber`:
/// toward first on a grounder to the first-base side (he covers the bag if
/// the first baseman has to field it), a few steps toward any other
/// grounder, and off the back of the mound toward the third-base line on a
/// ball to the outfield, where he backs up the throw to third or home (per
/// docs/BASEBALL.md, "Backing up and the pitcher's job").
fn pitcher_break(field: &FieldSpec, rubber: Vec3, target: Vec3, grounder: bool) -> Vec3 {
    let first = cover_pos(field, 0);
    let toward = if grounder && target.x * first.x > 0.0 {
        first
    } else if grounder {
        target
    } else {
        // Halfway up the third-base line.
        (cover_pos(field, field.base_count().saturating_sub(1))
            + cover_pos(field, field.base_count()))
            * 0.5
    };
    let step = Vec3::new(toward.x - rubber.x, 0.0, toward.z - rubber.z);
    let len = step.length();
    if len < 1e-3 {
        return rubber;
    }
    rubber + step / len * len.min(PITCHER_BREAK)
}

/// The pitcher is a fielder the moment the ball is hit: he breaks off the
/// mound on contact and jogs back to the rubber when the play is over.
/// Parks whose pitcher throws from outside the field (zone parks) keep him
/// where he is.
#[allow(clippy::type_complexity)]
fn pitcher_reacts(
    mut events: MessageReader<BallInPlayEvent>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    active: Res<ActivePlay>,
    mut rubber: Local<Option<Vec3>>,
    mut pitchers: Query<(Entity, &Transform, &mut MoveIntent), (With<Pitcher>, Without<Fielder>)>,
) {
    let hit = events.read().last().map(|ev| {
        (
            ev.landing,
            ev.contact_class == rules::ContactClass::Grounder,
        )
    });
    if !field.zones.is_empty() {
        return;
    }
    for (entity, tf, mut intent) in &mut pitchers {
        if let Some((landing, grounder)) = hit {
            let home = *rubber.get_or_insert(tf.translation);
            if active.cover.iter().any(|(_, e)| *e == entity) {
                continue; // covering first: `assign_on_contact` sent him
            }
            intent.target = Some(pitcher_break(&field, home, landing, grounder));
            intent.speed = ruleset.pace.fielder_speed;
        } else if play.phase != Phase::InPlay
            && let Some(home) = rubber.take()
        {
            intent.target = Some(home);
            intent.speed = ruleset.pace.fielder_speed;
        }
    }
}

/// On contact the whole defense reacts: the fielder who can reach the
/// predicted landing point soonest takes the chase (first step and sprint
/// speed included — not just whoever is nearest), each base gets covered by
/// the nearest free fielder, and the best remaining fielder backs up the
/// landing spot from deeper.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn assign_on_contact(
    mut events: MessageReader<BallInPlayEvent>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    mut fielders: Query<(Entity, &Transform, &mut MoveIntent), With<Fielder>>,
    grades: Query<&FielderGrades>,
    knocked: Query<&crate::game::traffic::Knocked>,
    catchers: Query<(), With<CatcherRole>>,
    indices: Query<&Fielder>,
    mut pitchers: Query<(Entity, &mut MoveIntent), (With<Pitcher>, Without<Fielder>)>,
    bases: Res<rules::Bases>,
    time: Res<Time>,
    mut active: ResMut<ActivePlay>,
) {
    let pace = &ruleset.pace;
    // Positions, where the park has a regular defense: then each bag has
    // its man (docs/BASEBALL.md, "Infield duties"); otherwise the nearest
    // free fielder takes it.
    let roles = rules::positions(&field);
    let role_of = |e: Entity| {
        let i = indices.get(e).ok()?.index;
        roles.as_ref()?.get(i).copied()
    };
    let now = time.elapsed_secs();
    // Time for `fielder` at `from` to reach `to` at his own range — plus,
    // for one a car knocked down, the time until he is back up.
    let reach = |fielder: Entity, from: Vec3, to: Vec3| {
        let mut own = pace.clone();
        own.fielder_speed = chase_speed(&grades, fielder, pace);
        let down = knocked
            .get(fielder)
            .map_or(0.0, |k| (k.until - now).max(0.0));
        rules::catch_time(from, to, &own) + down + call_off_penalty(from, to)
    };
    for ev in events.read() {
        // Everyone, ranked by how soon they could reach the landing point.
        let mut ranked: Vec<(Entity, Vec3)> = fielders
            .iter()
            .map(|(entity, tf, _)| (entity, tf.translation))
            .collect();
        // A grounder is cut off on its roll path, not chased from its first
        // bounce (which sits a few metres in front of the plate, where only
        // the battery can get to it): the infielder who can get in front of
        // it takes the chase and the rest cover the bags.
        let mut cutoff = None;
        let mut target = ev.landing;
        if ev.contact_class == rules::ContactClass::Grounder {
            let spots: Vec<Vec3> = ranked.iter().map(|(_, p)| *p).collect();
            (cutoff, target) = rules::ground_intercept(&spots, ev.landing, ev.launch, pace);
        }
        let target = cap_inside_fence(target, &field, INTERCEPT_FENCE_MARGIN);
        ranked.sort_by(|a, b| reach(a.0, a.1, target).total_cmp(&reach(b.0, b.1, target)));
        if let Some(i) = cutoff {
            // `ranked` was reordered above; find the cut-off fielder by
            // entity, not by his pre-sort index.
            let entity = fielders
                .iter()
                .nth(i)
                .map(|(e, _, _)| e)
                .filter(|e| !knocked.contains(*e));
            if let Some(pos) = ranked.iter().position(|(e, _)| Some(*e) == entity) {
                let chaser = ranked.remove(pos);
                ranked.insert(0, chaser);
            }
        }
        let Some(&(chaser, _)) = ranked.first() else {
            continue;
        };
        if let Ok((_, _, mut intent)) = fielders.get_mut(chaser) {
            intent.target = Some(target);
            intent.speed = chase_speed(&grades, chaser, pace);
        }

        // Cover every base (home included) with the nearest free fielder.
        let mut free: Vec<(Entity, Vec3)> = ranked
            .iter()
            .filter(|(entity, _)| *entity != chaser)
            .copied()
            .collect();
        active.cover.clear();
        // With nobody on, a grounder leaves the plate with nothing to
        // guard: the catcher goes down the line to back up first instead
        // (per docs/BASEBALL.md, "Backing up and the pitcher's job").
        let grounder = ev.contact_class == rules::ContactClass::Grounder;
        let nobody_on = (0..bases.count()).all(|b| !bases.is_occupied(b));
        let catcher_trails = grounder && nobody_on && field.zones.is_empty();
        let busy = role_of(chaser);
        for base in 0..=field.base_count() {
            if catcher_trails && base == field.base_count() {
                break;
            }
            // A bag inside the fenced yard is covered from the fence.
            let spot = cover_spot(&field, base);
            let duty_pos = rules::cover_for(&field, base, target, busy);
            // The first baseman is playing the ball: the pitcher, who broke
            // toward first on the swing, takes the bag.
            if duty_pos == Some(rules::Position::Pitcher)
                && let Some((pitcher, mut intent)) = pitchers.iter_mut().next()
            {
                intent.target = Some(spot);
                intent.speed = pace.fielder_speed;
                active.cover.push((base, pitcher));
                continue;
            }
            let duty =
                duty_pos.and_then(|pos| free.iter().position(|(e, _)| role_of(*e) == Some(pos)));
            let Some(i) = duty.or_else(|| {
                free.iter()
                    .enumerate()
                    .min_by(|a, b| {
                        horizontal_distance(a.1.1, spot)
                            .total_cmp(&horizontal_distance(b.1.1, spot))
                    })
                    .map(|(i, _)| i)
            }) else {
                break;
            };
            let (coverer, _) = free.remove(i);
            if let Ok((_, _, mut intent)) = fielders.get_mut(coverer) {
                intent.target = Some(spot);
                intent.speed = chase_speed(&grades, coverer, pace);
            }
            active.cover.push((base, coverer));
        }

        if catcher_trails && let Some(i) = free.iter().position(|(e, _)| catchers.contains(*e)) {
            let (catcher, _) = free.remove(i);
            if let Ok((_, _, mut intent)) = fielders.get_mut(catcher) {
                intent.target = Some(bag_backup_spot(&field, 0, target));
                intent.speed = chase_speed(&grades, catcher, pace);
            }
        }

        // On a ball to the outfield, the middle infielder on its side goes
        // out on the line to second as the cutoff man.
        if !grounder
            && roles.is_some()
            && let Some(i) = free
                .iter()
                .position(|(e, _)| role_of(*e) == Some(rules::cutoff_for(&field, target)))
        {
            let (cutoff, _) = free.remove(i);
            if let Ok((_, _, mut intent)) = fielders.get_mut(cutoff) {
                intent.target = Some(rules::cutoff_spot(&field, target));
                intent.speed = chase_speed(&grades, cutoff, pace);
            }
        }

        // The best fielder still free trails the play from behind the
        // landing spot in case the ball gets past the chaser.
        if let Some(&(backup, _)) = free.first() {
            let out = Vec3::new(target.x, 0.0, target.z).normalize_or_zero();
            let spot =
                cap_inside_fence(target + out * BACKUP_DEPTH, &field, INTERCEPT_FENCE_MARGIN);
            if let Ok((_, _, mut intent)) = fielders.get_mut(backup) {
                intent.target = Some(spot);
                intent.speed = chase_speed(&grades, backup, pace);
            }
            free.remove(0);
        }

        // Whoever is left backs up a bag: nobody stands and watches.
        for base in backup_order(grounder) {
            if base >= field.base_count() {
                continue;
            }
            let spot = bag_backup_spot(&field, base, target);
            let Some(i) = free
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    horizontal_distance(a.1.1, spot).total_cmp(&horizontal_distance(b.1.1, spot))
                })
                .map(|(i, _)| i)
            else {
                break;
            };
            let (man, _) = free.remove(i);
            if let Ok((_, _, mut intent)) = fielders.get_mut(man) {
                intent.target = Some(spot);
                intent.speed = chase_speed(&grades, man, pace);
            }
        }

        active.state = PlayState::Chasing {
            chaser,
            bounced: false,
        };
        active.possessor = None;
        active.landed_at = None;
        active.clear_hands();
    }
}

/// Query alias for reading fielder positions while the ball query is also
/// live (keeps clippy's type-complexity check happy).
/// The pitcher is in it: he takes the throw at first when he covers.
type FielderSpots<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Transform),
    (Or<(With<Fielder>, With<Pitcher>)>, Without<Baseball>),
>;

/// Runs the live chase: while the ball is airborne the chaser re-plans its
/// intercept from the ball's actual state each frame and gloves it if it
/// arrives in time; after the bounce it runs the ball down and gathers it
/// into the hold. Each physical milestone is reported as a [`LiveBallEvent`].
#[allow(clippy::too_many_arguments)]
fn chase_and_gather(
    time: Res<Time>,
    mut active: ResMut<ActivePlay>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    bases: Res<rules::Bases>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    settings: Option<Res<Settings>>,
    wind: Res<rules::Wind>,
    mut ball_q: Query<(Entity, &Transform, &mut Velocity), With<Baseball>>,
    mut fielders: Query<(Entity, &Transform, &mut MoveIntent), With<Fielder>>,
    grades: Query<&FielderGrades>,
    knocked: Query<(), With<crate::game::traffic::Knocked>>,
    mut reports: MessageWriter<LiveBallEvent>,
    mut commands: Commands,
) {
    let PlayState::Chasing { chaser, bounced } = active.state else {
        return;
    };
    // A car took the chaser out: the nearest fielder still standing takes
    // the ball over (nobody, if every one is down — the play clock calls it).
    if knocked.contains(chaser) {
        let ball = ball_q.single().map(|(_, tf, _)| tf.translation);
        if let Ok(ball) = ball
            && let Some((next, _)) = fielders
                .iter()
                .filter(|(e, _, _)| !knocked.contains(*e))
                .map(|(e, tf, _)| (e, horizontal_distance(tf.translation, ball)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            active.state = PlayState::Chasing {
                chaser: next,
                bounced,
            };
        }
        return;
    }
    // The play was called (foul, or the clock ran out): stop performing.
    if play.phase != Phase::InPlay {
        return;
    }
    let Ok((ball_entity, ball_tf, mut ball_vel)) = ball_q.single_mut() else {
        return;
    };
    let ball_pos = ball_tf.translation;

    let Ok((_, chaser_tf, _)) = fielders.get(chaser) else {
        // (The pitcher let a throw by: he is no chaser. The nearest fielder
        // goes after it.)
        active.state = fielders
            .iter()
            .min_by(|a, b| {
                horizontal_distance(a.1.translation, ball_pos)
                    .total_cmp(&horizontal_distance(b.1.translation, ball_pos))
            })
            .filter(|_| play.live_run().is_some())
            .map_or(PlayState::Done, |(next, ..)| PlayState::Chasing {
                chaser: next,
                bounced,
            });
        return;
    };
    let chaser_pos = chaser_tf.translation;
    let d = horizontal_distance(ball_pos, chaser_pos);
    let lunging = active.lunge.filter(|l| l.man == chaser).map(|l| l.kind);
    let reach = active.reach_of(chaser, time.elapsed_secs());

    if !bounced {
        // Catch: on the ball as it drops in, before it touches grass. A ball
        // at the edge of reach is a full-extension dive; anything closer is a
        // routine glove-up.
        // (A man in the air takes it on the way up too: a line drive.)
        let dropping = ball_vel.linvel.y < 0.0 || lunging.is_some();
        if d < reach.catch && ball_pos.y < reach.height && dropping {
            ball_vel.linvel = Vec3::ZERO;
            ball_vel.angvel = Vec3::ZERO;
            commands.entity(ball_entity).remove::<InFlight>();
            let catch_clip = if d > 0.85 {
                AnimClip::Dive
            } else {
                AnimClip::GloveUp
            };
            if lunging.is_none() {
                commands.entity(chaser).insert(Playing::new(catch_clip));
            }
            if let Ok((_, _, mut intent)) = fielders.get_mut(chaser) {
                intent.target = None;
            }
            let arm = grades_of(&grades, chaser).arm_factor();
            reports.write(LiveBallEvent::Caught { pos: ball_pos, arm });
            active.possessor = Some(chaser);
            // The same tag-up read flow calls: a runner tagging from third
            // draws the throw home.
            let live = play.live_run().is_some();
            let tagging = !live
                && matches!(
                    rules::resolve_catch(
                        ball_pos,
                        &bases,
                        score.outs,
                        play.runners_going(),
                        play.runner_orders().lead,
                        &field,
                        &ruleset.with_arm(arm),
                    ),
                    rules::OutKind::Fly {
                        tag: rules::TagUp::Scores | rules::TagUp::ThrownOut,
                        ..
                    }
                );
            active.state = if tagging || live {
                PlayState::Holding {
                    holder: chaser,
                    held_at: time.elapsed_secs(),
                    race_time: play.since_contact(time.elapsed_secs()),
                    tag_throw: tagging,
                }
            } else {
                PlayState::Done
            };
            return;
        }
        // First bounce: the fair/foul call point; from here it's a ground ball.
        if ball_pos.y < BOUNCE_HEIGHT && ball_vel.linvel.y <= 0.0 {
            reports.write(LiveBallEvent::Landed { pos: ball_pos });
            active.landed_at = Some(play.since_contact(time.elapsed_secs()));
            active.state = PlayState::Chasing {
                chaser,
                bounced: true,
            };
            return;
        }
        // Still in the air: re-plan the intercept from the live ball state —
        // this is where the chaser "adjusts" as drag and Magnus bend the ball.
        // Zone-aware: a fly headed into a house is played off the wall.
        let landing = rules::trace_flight(
            ball_pos,
            ball_vel.linvel,
            ball_vel.angvel,
            BALL_DRAG_FACTOR,
            MAGNUS_FACTOR,
            wind.0,
            &field.zones,
        )
        .landing;
        if let Ok((_, _, mut intent)) = fielders.get_mut(chaser) {
            intent.target = Some(cap_inside_fence(landing, &field, INTERCEPT_FENCE_MARGIN));
            intent.speed = chase_speed(&grades, chaser, &ruleset.pace);
        }
        return;
    }

    // Ground ball: whoever can get his glove on it first takes it. The chaser
    // was picked at contact; a ball that skips past him, or rolls to the man
    // backing him up, is the other man's — nobody runs by a ball so a team
    // mate further away can come and get it.
    let ground_secs = |fielder: Entity, from: Vec3| {
        let mut own = ruleset.pace.clone();
        own.fielder_speed = chase_speed(&grades, fielder, &ruleset.pace);
        // Mid-play everyone is already reading the ball: no first step.
        own.reaction_secs = 0.0;
        rules::ground_reach_secs(from, ball_pos, ball_vel.linvel, &own)
    };
    let chaser_secs = ground_secs(chaser, chaser_pos);
    // A manual defense hands the ball over itself (the switch button):
    // the man the player is running never has it taken off him.
    let manual =
        defense_control(&score, &controllers, settings.as_deref()) == FieldingControl::Manual;
    let takeover = fielders
        .iter()
        .filter(|_| !manual)
        .filter(|(e, tf, _)| {
            *e != chaser
                && !knocked.contains(*e)
                && !active.cover.iter().any(|(_, c)| c == e)
                && horizontal_distance(tf.translation, ball_pos) < HANDOFF_AT_FEET_M
        })
        .map(|(e, tf, _)| (e, ground_secs(e, tf.translation)))
        .filter(|(_, secs)| *secs + HANDOFF_SECS < chaser_secs)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((next, _)) = takeover {
        // The old chaser trails the ball now, in case it gets by again.
        let roll = Vec3::new(ball_vel.linvel.x, 0.0, ball_vel.linvel.z).normalize_or_zero();
        let trail = cap_loose_ball(ball_pos + roll * BACKUP_DEPTH, &field, GROUND_FENCE_MARGIN);
        if let Ok((_, _, mut intent)) = fielders.get_mut(chaser) {
            intent.target = Some(trail);
        }
        active.state = PlayState::Chasing {
            chaser: next,
            bounced: true,
        };
        return;
    }

    // Run at the real ball until it's in reach, then gather it into the
    // hold — the throw decision comes in `hold_and_throw`.
    if d < reach.gather && ball_pos.y < 1.2 {
        ball_vel.linvel = Vec3::ZERO;
        ball_vel.angvel = Vec3::ZERO;
        if lunging.is_none() {
            commands
                .entity(chaser)
                .insert(Playing::new(AnimClip::ScoopBall));
        }
        if let Ok((_, _, mut intent)) = fielders.get_mut(chaser) {
            intent.target = None;
        }
        active.state = PlayState::Holding {
            holder: chaser,
            held_at: time.elapsed_secs(),
            race_time: play.since_contact(time.elapsed_secs()),
            tag_throw: false,
        };
        active.possessor = Some(chaser);
    } else if let Ok((_, tf, mut intent)) = fielders.get_mut(chaser) {
        // Get in front of it: aim for the spot on its roll where the chaser
        // meets the ball, falling back to the ball itself once it has slowed
        // enough to be run down (or when it can't be headed off at all).
        let spot =
            rules::ground_intercept_from(tf.translation, ball_pos, ball_vel.linvel, &ruleset.pace)
                .unwrap_or(ball_pos);
        intent.target = Some(cap_loose_ball(spot, &field, GROUND_FENCE_MARGIN));
        intent.speed = chase_speed(&grades, chaser, &ruleset.pace);
    }
}

/// The holder throws: to whatever base the human defense aims (hold the
/// base's direction and press action) on the honest race clock, or, once the
/// hold window lapses, to the most reasonable out on the backdated gather
/// clock — so the analytic outcome never punishes the presentation delay.
/// Under [`FieldingControl::Manual`] the ball is the player's until he lets
/// a throw go ([`Charge`]) or steps on a bag for the force
/// ([`step_on_bag`]), all of it on the honest clock.
#[allow(clippy::too_many_arguments)]
fn hold_and_throw(
    time: Res<Time>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    bases: Res<rules::Bases>,
    hands: DefenseHands,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(&mut Transform, &mut Velocity), With<Baseball>>,
    fielders: FielderSpots,
    grades: Query<&FielderGrades>,
    knocked: Query<(), With<crate::game::traffic::Knocked>>,
    mut reports: MessageWriter<LiveBallEvent>,
    mut commands: Commands,
) {
    let PlayState::Holding {
        holder,
        held_at,
        race_time,
        tag_throw,
    } = active.state
    else {
        return;
    };
    // A tag-up throw leaves after the call is decided (the play is
    // `resolved` but still `InPlay` until the throw arrives).
    // (Live runners: `live::play_live_ball` has the ball.)
    if play.phase != Phase::InPlay || play.live_run().is_some() {
        return;
    }
    let Ok((mut ball_tf, mut ball_vel)) = ball_q.single_mut() else {
        return;
    };

    // The ball sits in the holder's glove while the decision is made.
    if let Ok((_, holder_tf)) = fielders.get(holder) {
        ball_tf.translation = glove_spot(holder_tf);
    }
    ball_vel.linvel = Vec3::ZERO;
    ball_vel.angvel = Vec3::ZERO;

    let now = time.elapsed_secs();
    // Every race this throw starts runs at the holder's own arm.
    let arm = grades_of(&grades, holder).arm_factor();
    let intent = hands.intent();
    let outs = hands.score.outs;
    let up_at = active.up_at(holder);
    let own_ball = manual::holds_manually(hands.control(), tag_throw, &ruleset);
    active.by_hand = own_ball;
    // The throw a player lets go: which way, and how long he held it.
    let released = match hands.control() {
        FieldingControl::Manual if own_ball => {
            Charge::follow(&mut active.charge, &intent, now, up_at)
        }
        FieldingControl::Assisted if intent.action && now >= up_at => Some((intent.aim, 0.0)),
        _ => None,
    };
    let aimed = released.and_then(|(aim, _)| rules::aimed_base(aim, &field));
    // Off the ground first, whatever he does with it.
    if now < up_at {
        return;
    }
    let going = play.runners_going();
    let landed = active.landed_at.unwrap_or(0.0);
    let from = ball_tf.translation;
    if own_ball
        && released.is_none()
        && let Some((base, race_time)) = step_on_bag(
            from,
            play.since_contact(now),
            landed,
            &bases,
            going,
            outs,
            &field,
            &ruleset,
        )
    {
        // His foot is on the bag: the throw's race with no throw in it. A
        // double play still goes on to first.
        let two = matches!(
            rules::resolve_thrown(
                from,
                race_time,
                landed,
                base,
                &bases,
                going,
                outs,
                play.runner_orders(),
                &field,
                &ruleset.with_arm(arm),
            ),
            rules::Outcome::DoublePlay { .. }
        );
        reports.write(LiveBallEvent::Thrown {
            pos: from,
            base,
            race_time,
            landed_secs: landed,
            arm,
            wild: false,
        });
        active.state = PlayState::Thrown {
            catcher: holder,
            relay_to: two.then_some(0),
        };
        active.charge = None;
        return;
    }
    // How long he held the button is what's on the throw.
    let (power, over) = released.map_or((1.0, false), |(_, held)| {
        let dist = aimed.map_or(0.0, |b| horizontal_distance(from, cover_pos(&field, b)));
        manual::throw_power(held, dist)
    });
    let arm = arm * power;
    let ruleset = ruleset.with_arm(arm);
    // Yard rules: the throw goes at a runner off his post, or in to the
    // post the batter stops at — the same pure play flow will call.
    let peg = (ruleset.counts.peg_outs
        && !tag_throw
        && now - held_at >= ruleset.pace.auto_throw_delay_secs)
        .then(|| {
            rules::resolve_peg(
                ball_tf.translation,
                race_time,
                &bases,
                going,
                &field,
                &ruleset,
            )
        });
    if ruleset.counts.peg_outs && !tag_throw && peg.is_none() {
        return;
    }
    let (base, throw_time) = if let Some(peg) = peg {
        (peg.base, race_time)
    } else if tag_throw {
        if now - held_at < ruleset.pace.throw_transfer_secs {
            return;
        }
        (field.base_count(), race_time)
    } else if let Some(base) = aimed {
        (base, play.since_contact(now))
    } else if own_ball {
        // Let go with no base picked, or held so long the game steps in:
        // the sensible throw, on the clock as it stands.
        if released.is_none() && now - held_at < manual::MANUAL_HOLD_SECS {
            return;
        }
        let honest = play.since_contact(now);
        let target = rules::throw_target(
            from,
            honest,
            landed,
            &bases,
            going,
            outs,
            &field,
            &ruleset.pace,
        );
        (target, honest)
    } else if now - held_at >= ruleset.pace.auto_throw_delay_secs {
        // A man who dove for it throws from when he was up.
        let race_time = race_time.max(play.since_contact(up_at));
        let target = rules::throw_target(
            ball_tf.translation,
            race_time,
            landed,
            &bases,
            going,
            outs,
            &field,
            &ruleset.pace,
        );
        (target, race_time)
    } else {
        return;
    };

    // Same pure race flow will run: if this throw turns two, the receiver
    // fires the visible relay on to first.
    let orders = play.runner_orders();
    let outcome = (!tag_throw).then(|| {
        rules::resolve_thrown(
            ball_tf.translation,
            throw_time,
            landed,
            base,
            &bases,
            going,
            outs,
            orders,
            &field,
            &ruleset,
        )
    });
    let relay_to = outcome
        .filter(|outcome| !over && matches!(outcome, rules::Outcome::DoublePlay { .. }))
        .map(|_| 0);
    // A throw the race says sails goes high and on past the bag, over the
    // first baseman's glove, and rolls out toward the fence.
    let sails = over || outcome == Some(rules::Outcome::ThrowingError);

    // A peg flies at the runner, chest high; nobody covers in the yard, so
    // whoever stands nearest the aim takes it in.
    let target_pos = peg.map_or_else(|| cover_pos(&field, base), |p| p.aim);
    let receiver = active
        .cover
        .iter()
        .find(|(b, _)| *b == base && peg.is_none())
        .map(|&(_, entity)| entity)
        .or_else(|| {
            fielders
                .iter()
                .filter(|(entity, _)| *entity != holder && !knocked.contains(*entity))
                .min_by(|a, b| {
                    horizontal_distance(a.1.translation, target_pos)
                        .total_cmp(&horizontal_distance(b.1.translation, target_pos))
                })
                .map(|(entity, _)| entity)
        });

    let aim = if sails {
        let on = Vec3::new(target_pos.x - from.x, 0.0, target_pos.z - from.z).normalize_or_zero();
        target_pos + on * SAIL_PAST_M + Vec3::Y * SAIL_HIGH_M
    } else if peg.is_some_and(|p| p.peg) {
        target_pos + Vec3::Y * 1.1
    } else {
        target_pos + Vec3::Y * 0.6
    };
    ball_vel.linvel = lob_velocity(from, aim);
    ball_vel.angvel = Vec3::ZERO;
    if let Some(receiver) = receiver {
        commands
            .entity(receiver)
            .insert(Playing::new(AnimClip::GloveUp));
    }
    reports.write(LiveBallEvent::Thrown {
        pos: from,
        base,
        race_time: throw_time,
        landed_secs: landed,
        arm,
        wild: over,
    });
    active.state = PlayState::Thrown {
        catcher: receiver.unwrap_or(holder),
        relay_to,
    };
    active.possessor = None;
}

/// The bag the man with the ball at `at` is standing on, if stepping on it
/// now (`now` on the contact clock) gets the runner forced there, and the
/// race time to call it with: a throw from the bag to the bag, already made.
#[allow(clippy::too_many_arguments)]
fn step_on_bag(
    at: Vec3,
    now: f32,
    landed: f32,
    bases: &rules::Bases,
    going: bool,
    outs: u32,
    field: &FieldSpec,
    rules: &Ruleset,
) -> Option<(usize, f32)> {
    let base = (0..=field.base_count())
        .find(|&b| horizontal_distance(at, cover_pos(field, b)) < manual::BAG_TOUCH_M)?;
    let race_time = now - rules.pace.throw_transfer_secs;
    matches!(
        rules::resolve_thrown(
            at,
            race_time,
            landed,
            base,
            bases,
            going,
            outs,
            rules::RunnerCall::Neutral,
            field,
            rules,
        ),
        rules::Outcome::Out(rules::OutKind::Ground)
            | rules::Outcome::DoublePlay { .. }
            | rules::Outcome::FieldersChoice { .. }
    )
    .then_some((base, race_time))
}

/// The throw arrives: the receiver stops the ball dead — or, on a double
/// play, pivots and fires the relay leg on to the next bag. The final
/// arrival is reported as [`LiveBallEvent::Settled`]: the cue flow waits
/// for before announcing a call that was decided at the throw.
fn receive_throw(
    field: Res<FieldSpec>,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(Entity, &Transform, &mut Velocity), With<Baseball>>,
    fielders: FielderSpots,
    mut reports: MessageWriter<LiveBallEvent>,
    mut commands: Commands,
) {
    let PlayState::Thrown { catcher, relay_to } = active.state else {
        return;
    };
    let Ok((ball_entity, ball_tf, mut ball_vel)) = ball_q.single_mut() else {
        return;
    };
    let Ok((_, catcher_tf)) = fielders.get(catcher) else {
        active.state = PlayState::Done;
        reports.write(LiveBallEvent::Settled);
        return;
    };
    let arrived = ball_tf.translation.distance(catcher_tf.translation) < 1.0
        || (ball_tf.translation.y < 0.15 && ball_vel.linvel.length() < 2.0);
    if !arrived {
        return;
    }
    if let Some(base) = relay_to {
        let target_pos = cover_pos(&field, base);
        let pivot = active
            .cover
            .iter()
            .find(|(b, _)| *b == base)
            .map(|&(_, entity)| entity)
            .filter(|&entity| entity != catcher)
            .or_else(|| {
                fielders
                    .iter()
                    .filter(|(entity, _)| *entity != catcher)
                    .min_by(|a, b| {
                        horizontal_distance(a.1.translation, target_pos)
                            .total_cmp(&horizontal_distance(b.1.translation, target_pos))
                    })
                    .map(|(entity, _)| entity)
            });
        if let Some(pivot) = pivot {
            ball_vel.linvel = lob_velocity(ball_tf.translation, target_pos + Vec3::Y * 0.6);
            ball_vel.angvel = Vec3::ZERO;
            commands
                .entity(pivot)
                .insert(Playing::new(AnimClip::GloveUp));
            active.state = PlayState::Thrown {
                catcher: pivot,
                relay_to: None,
            };
            return;
        }
    }
    ball_vel.linvel = Vec3::ZERO;
    ball_vel.angvel = Vec3::ZERO;
    commands.entity(ball_entity).remove::<InFlight>();
    active.state = PlayState::Done;
    active.possessor = Some(catcher);
    reports.write(LiveBallEvent::Settled);
}

/// Where a fielder holds the ball: up at his glove, above the rig root.
fn glove_spot(fielder_tf: &Transform) -> Vec3 {
    fielder_tf.translation + Vec3::Y * 0.5
}

/// A possessed ball goes where its fielder goes. Without this a caught fly or
/// a received throw was only stopped dead: the dynamic body then dropped onto
/// the grass and lay there, in plain view, while the fielder jogged back to
/// his spot holding nothing. Runs through the result pause too (the fielder
/// carries it off); once the next pitch is being set up the ball belongs to
/// the mound reset, so possession lapses.
fn carry_possessed_ball(
    play: Res<Play>,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(&mut Transform, &mut Velocity), With<Baseball>>,
    fielders: FielderSpots,
) {
    let Some(holder) = active.possessor else {
        return;
    };
    if !matches!(play.phase, Phase::InPlay | Phase::Result) {
        active.possessor = None;
        return;
    }
    let (Ok((mut ball_tf, mut ball_vel)), Ok((_, holder_tf))) =
        (ball_q.single_mut(), fielders.get(holder))
    else {
        return;
    };
    ball_tf.translation = glove_spot(holder_tf);
    ball_vel.linvel = Vec3::ZERO;
    ball_vel.angvel = Vec3::ZERO;
}

/// A human defense steers the chaser directly: while the stick is deflected
/// the fielder runs where it points (screen aim → world, same mapping as the
/// throw selector) instead of the auto intercept — risk and reward, since a
/// missed route means a dropped-in hit. Under [`FieldingControl::Assisted`]
/// a centred stick hands him back to the auto intercept; under
/// [`FieldingControl::Manual`] he stands where the player left him. Runs
/// after `chase_and_gather` so the override wins the frame; the CPU (and
/// [`FieldingControl::Auto`]) never steers.
#[allow(clippy::too_many_arguments)]
fn steer_chaser(
    play: Res<Play>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    settings: Option<Res<Settings>>,
    intents: Res<Intents>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    active: Res<ActivePlay>,
    mut fielders: Query<(&Transform, &mut MoveIntent), With<Fielder>>,
    grades: Query<&FielderGrades>,
) {
    let PlayState::Chasing { chaser, .. } = active.state else {
        return;
    };
    if play.phase != Phase::InPlay {
        return;
    }
    let control = defense_control(&score, &controllers, settings.as_deref());
    if control == FieldingControl::Auto {
        return;
    }
    let aim = intents.get(score.fielding_team()).aim;
    let Ok((tf, mut intent)) = fielders.get_mut(chaser) else {
        return;
    };
    if aim.length() < rules::AIM_DEADZONE {
        if control == FieldingControl::Manual && intent.target.is_some() {
            intent.target = None;
        }
        return;
    }
    let dir = Vec3::new(rules::aim_to_world_x(aim.x), 0.0, aim.y).normalize_or_zero();
    intent.target = Some(cap_inside_fence(
        tf.translation + dir * 4.0,
        &field,
        GROUND_FENCE_MARGIN,
    ));
    intent.speed = chase_speed(&grades, chaser, &ruleset.pace);
}

/// The switch button (the manager's-call button, free while the ball is
/// live) hands the chase to the team mate who can get to the ball soonest
/// — where a fly is coming down, or the ball itself once it is on the
/// grass. Pressed again it hands it back. A cover man who takes the ball
/// gives his bag to the fielder he took it from. Human defenses only, and
/// not under [`FieldingControl::Auto`].
#[allow(clippy::too_many_arguments)]
fn switch_fielder(
    play: Res<Play>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    settings: Option<Res<Settings>>,
    intents: Res<Intents>,
    ruleset: Res<Ruleset>,
    wind: Res<rules::Wind>,
    field: Res<FieldSpec>,
    mut active: ResMut<ActivePlay>,
    ball_q: Query<(&Transform, &Velocity), With<Baseball>>,
    fielders: Query<(Entity, &Transform), With<Fielder>>,
    mut moves: Query<&mut MoveIntent, With<Fielder>>,
    grades: Query<&FielderGrades>,
    knocked: Query<(), With<crate::game::traffic::Knocked>>,
) {
    let PlayState::Chasing { chaser, bounced } = active.state else {
        return;
    };
    if play.phase != Phase::InPlay || !intents.get(score.fielding_team()).tactic {
        return;
    }
    if defense_control(&score, &controllers, settings.as_deref()) == FieldingControl::Auto {
        return;
    }
    let Ok((ball_tf, ball_vel)) = ball_q.single() else {
        return;
    };
    let goal = if bounced {
        ball_tf.translation
    } else {
        rules::trace_flight(
            ball_tf.translation,
            ball_vel.linvel,
            ball_vel.angvel,
            BALL_DRAG_FACTOR,
            MAGNUS_FACTOR,
            wind.0,
            &field.zones,
        )
        .landing
    };
    let Some(next) = best_switch(chaser, goal, &fielders, &grades, &knocked, &ruleset.pace) else {
        return;
    };
    // The man he took it from goes to the bag he left, or trails the ball in
    // case it gets by.
    let out = Vec3::new(goal.x, 0.0, goal.z).normalize_or_zero();
    let mut send = cap_loose_ball(goal + out * BACKUP_DEPTH, &field, GROUND_FENCE_MARGIN);
    for (base, man) in active.cover.iter_mut() {
        if *man == next {
            *man = chaser;
            send = cover_spot(&field, *base);
        }
    }
    if let Ok(mut intent) = moves.get_mut(chaser) {
        intent.target = Some(send);
        intent.speed = chase_speed(&grades, chaser, &ruleset.pace);
    }
    active.state = PlayState::Chasing {
        chaser: next,
        bounced,
    };
}

/// The fielder other than `chaser` who reaches `goal` soonest at his own
/// range (nobody a car has knocked down).
fn best_switch(
    chaser: Entity,
    goal: Vec3,
    fielders: &Query<(Entity, &Transform), With<Fielder>>,
    grades: &Query<&FielderGrades>,
    knocked: &Query<(), With<crate::game::traffic::Knocked>>,
    pace: &PaceTuning,
) -> Option<Entity> {
    fielders
        .iter()
        .filter(|(e, _)| *e != chaser && !knocked.contains(*e))
        .map(|(e, tf)| {
            let mut own = pace.clone();
            own.fielder_speed = chase_speed(grades, e, pace);
            (e, rules::catch_time(tf.translation, goal, &own))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(e, _)| e)
}

/// Publishes [`ControlledFielder`]: the man a human defense is playing the
/// ball with this frame.
fn publish_controlled(
    play: Res<Play>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    settings: Option<Res<Settings>>,
    active: Res<ActivePlay>,
    mut controlled: ResMut<ControlledFielder>,
) {
    let human = play.phase == Phase::InPlay
        && defense_control(&score, &controllers, settings.as_deref()) != FieldingControl::Auto;
    let man = match active.state {
        _ if !human => None,
        PlayState::Chasing { chaser, .. } => Some(chaser),
        PlayState::Holding { holder, .. } => Some(holder),
        PlayState::Relayed { to, .. } => Some(to),
        _ => None,
    };
    controlled.set_if_neq(ControlledFielder(man));
}

/// During the result pause, everyone jogs back to their spot.
/// The men on the bags, and the one with the ball, hold where they are for
/// [`BAG_HOLD_SECS`] first ([`release_bag_men`] sends them).
#[allow(clippy::too_many_arguments)]
fn return_to_spots(
    time: Res<Time>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    bases: Res<rules::Bases>,
    score: Res<ScoreBoard>,
    at_bat: Res<crate::game::roster::AtBat>,
    mut active: ResMut<ActivePlay>,
    ruleset: Res<Ruleset>,
    mut fielders: Query<(Entity, &Fielder, &Transform, &mut MoveIntent)>,
) {
    if play.phase != Phase::Result || active.state == PlayState::Idle {
        return;
    }
    active.state = PlayState::Idle;
    active.clear_hands();
    let mut held: Vec<Entity> = active.cover.iter().map(|&(_, e)| e).collect();
    held.extend(active.possessor);
    active.cover.clear();
    for (entity, fielder, tf, mut intent) in &mut fielders {
        let spot = &rules::set_spot(
            &field,
            fielder.index,
            &bases,
            rules::Situation::of(&score, ruleset.counts.innings).facing(at_bat.0),
        );
        let away = Vec2::new(tf.translation.x - spot.x, tf.translation.z - spot.z).length();
        if away > 0.3 && held.contains(&entity) {
            // On the bag, or holding the ball: stay put for a beat. A man
            // still running to his bag stops where he is.
            intent.target = None;
        } else if away > 0.3 {
            send_to_spot(&mut intent, away, *spot, &ruleset);
        } else {
            // Still (near) set — but on an instantly-resolved play (a liner
            // caught the same frame the covers went out) this fielder may
            // hold a live cover order he hasn't taken a step on yet. The
            // play is over, so every outstanding fielding order is void:
            // without this clear he'd run to his cover base *after* the
            // play and park there, and this one-shot system has already
            // consumed the state that would call him back (TODO 30).
            intent.target = None;
        }
    }
    active.held = held;
    active.release_at = Some(time.elapsed_secs() + BAG_HOLD_SECS);
}

/// Sends a fielder `away` metres from his `spot` back to it: a jog for the
/// man who is close, a run for the one who backed up a bag across the
/// field, so everyone is set before the pitch.
fn send_to_spot(intent: &mut MoveIntent, away: f32, spot: Vec3, ruleset: &Ruleset) {
    intent.target = Some(spot);
    intent.speed = (away / RETURN_SECS).clamp(RETURN_SPEED, ruleset.pace.fielder_speed);
}

/// After their beat on the bag, the men [`return_to_spots`] held go back to
/// their spots too — or at once, if the next pitch is already being set up.
#[allow(clippy::too_many_arguments)]
fn release_bag_men(
    time: Res<Time>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    bases: Res<rules::Bases>,
    score: Res<ScoreBoard>,
    at_bat: Res<crate::game::roster::AtBat>,
    mut active: ResMut<ActivePlay>,
    ruleset: Res<Ruleset>,
    mut fielders: Query<(&Fielder, &Transform, &mut MoveIntent)>,
) {
    let Some(release_at) = active.release_at else {
        return;
    };
    if play.phase == Phase::Result && time.elapsed_secs() < release_at {
        return;
    }
    active.release_at = None;
    for entity in std::mem::take(&mut active.held) {
        let Ok((fielder, tf, mut intent)) = fielders.get_mut(entity) else {
            continue;
        };
        let spot = rules::set_spot(
            &field,
            fielder.index,
            &bases,
            rules::Situation::of(&score, ruleset.counts.innings).facing(at_bat.0),
        );
        let away = Vec2::new(tf.translation.x - spot.x, tf.translation.z - spot.z).length();
        if away > 0.3 {
            send_to_spot(&mut intent, away, spot, &ruleset);
        }
    }
}

/// The running-game throw's choreography, as `flow` stages it: the thrower
/// winds into the throw (the pitcher's spin move on a pickoff, the
/// catcher's pop on a steal), the nearest fielder (never the catcher) breaks
/// for the bag and takes the throw there, and once the call is made he
/// jogs back to his spot. The thrower's clip and the cover's chosen entity
/// are keyed per throw, so each starts exactly once.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn cover_duel_throw(
    play: Res<Play>,
    field: Res<FieldSpec>,
    bases: Res<rules::Bases>,
    score: Res<ScoreBoard>,
    at_bat: Res<crate::game::roster::AtBat>,
    ruleset: Res<Ruleset>,
    mut cover: Local<Option<(usize, DuelThrowKind, Entity)>>,
    mut gloved: Local<bool>,
    mut fielders: Query<
        (
            Entity,
            &Fielder,
            &Transform,
            &mut MoveIntent,
            Has<CatcherRole>,
        ),
        Without<Pitcher>,
    >,
    pitchers: Query<Entity, With<Pitcher>>,
    mut commands: Commands,
) {
    let Some(throw) = play.duel_throw() else {
        // The throw is over: send the cover man home.
        if let Some((_, _, entity)) = cover.take()
            && let Ok((_, fielder, _, mut intent, _)) = fielders.get_mut(entity)
        {
            intent.target = Some(rules::set_spot(
                &field,
                fielder.index,
                &bases,
                rules::Situation::of(&score, ruleset.counts.innings).facing(at_bat.0),
            ));
            intent.speed = RETURN_SPEED;
        }
        *gloved = false;
        return;
    };
    let key = (throw.target, throw.kind);
    if cover.is_none_or(|(t, k, _)| (t, k) != key) {
        // A fresh throw: the thrower goes into his throw, and the man whose
        // bag it is breaks for it (the first baseman holding the runner, the
        // second baseman on a steal of second, the shortstop on a pickoff
        // there, the third baseman at third) — or, in a park without
        // positions, the fielder nearest the bag.
        match throw.kind {
            DuelThrowKind::Pickoff => {
                for pitcher in &pitchers {
                    commands
                        .entity(pitcher)
                        .insert(Playing::new(AnimClip::ThrowRelease));
                }
            }
            DuelThrowKind::Steal => {
                for (entity, _, _, _, catcher) in &fielders {
                    if catcher {
                        commands
                            .entity(entity)
                            .insert(Playing::new(AnimClip::ThrowRelease));
                    }
                }
            }
        }
        let bag = cover_pos(&field, throw.target);
        let roles = rules::positions(&field);
        let duty = rules::duel_cover(throw.target, throw.kind == DuelThrowKind::Steal, at_bat.0)
            .and_then(|pos| rules::fielder_at(roles.as_deref()?, pos));
        let by_duty = duty.and_then(|index| {
            fielders
                .iter()
                .find(|(_, f, ..)| f.index == index)
                .map(|(entity, ..)| entity)
        });
        let nearest = by_duty.or_else(|| {
            fielders
                .iter()
                .filter(|(_, _, _, _, catcher)| !catcher)
                .min_by(|a, b| {
                    horizontal_distance(a.2.translation, bag)
                        .total_cmp(&horizontal_distance(b.2.translation, bag))
                })
                .map(|(entity, ..)| entity)
        });
        *cover = nearest.map(|entity| (key.0, key.1, entity));
        *gloved = false;
    }
    let Some((_, _, entity)) = *cover else {
        return;
    };
    let Ok((_, fielder, _, mut intent, _)) = fielders.get_mut(entity) else {
        return;
    };
    if throw.landed {
        if !*gloved {
            *gloved = true;
            commands
                .entity(entity)
                .insert(Playing::new(AnimClip::GloveUp));
        }
        // The tag is down — jog back while the call plays out.
        intent.target = Some(rules::set_spot(
            &field,
            fielder.index,
            &bases,
            rules::Situation::of(&score, ruleset.counts.innings).facing(at_bat.0),
        ));
        intent.speed = RETURN_SPEED;
        return;
    }
    intent.target = Some(cover_spot(&field, throw.target));
    intent.speed = ruleset.pace.fielder_speed;
}

/// Between pitches the defense sets for the situation: when runners move
/// (a walk, a steal, the half-inning turning over) or the outs change, an
/// idle fielder jogs to his new set spot — the first baseman to hold the
/// runner on, the middle infielders in to double-play depth and back
/// (`rules::set_spot`).
fn set_for_situation(
    play: Res<Play>,
    field: Res<FieldSpec>,
    bases: Res<rules::Bases>,
    score: Res<ScoreBoard>,
    at_bat: Res<crate::game::roster::AtBat>,
    ruleset: Res<Ruleset>,
    mut fielders: Query<(&Fielder, &Transform, &mut MoveIntent)>,
) {
    if !matches!(play.phase, Phase::PrePitch) || play.duel_throw().is_some() {
        return;
    }
    for (fielder, tf, mut intent) in &mut fielders {
        let spot = rules::set_spot(
            &field,
            fielder.index,
            &bases,
            rules::Situation::of(&score, ruleset.counts.innings).facing(at_bat.0),
        );
        // A man still jogging back to where he stood for the last batter
        // re-aims at this one's spot (a lefty moves the shade across).
        if intent
            .target
            .is_some_and(|t| Vec2::new(t.x - spot.x, t.z - spot.z).length() <= 0.3)
        {
            continue;
        }
        let away = Vec2::new(tf.translation.x - spot.x, tf.translation.z - spot.z).length();
        if away > 0.3 {
            send_to_spot(&mut intent, away, spot, &ruleset);
        } else if intent.target.is_some() {
            intent.target = None;
        }
    }
}

fn reset_active(mut active: ResMut<ActivePlay>) {
    active.state = PlayState::Idle;
    active.cover.clear();
    active.possessor = None;
    active.held.clear();
    active.release_at = None;
    active.clear_hands();
}

pub struct FieldingPlugin;

/// The fielding chain, so systems that react to where the defense ends up
/// this frame (`traffic`) can order after it inside
/// [`GameplayOrder::Fielding`](crate::game::GameplayOrder::Fielding).
#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldingChain;

impl Plugin for FieldingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActivePlay>()
            .init_resource::<ControlledFielder>()
            .init_resource::<ThrowCharge>()
            .add_systems(crate::game::game_start(), reset_active)
            .add_systems(
                Update,
                (
                    stamp_fielder_grades,
                    assign_on_contact,
                    pitcher_reacts,
                    manual::start_lunge,
                    chase_and_gather,
                    switch_fielder,
                    steer_chaser,
                    (
                        manual::steer_holder,
                        manual::carry_lunge,
                        manual::receive_cutoff,
                        manual::throw_to_cutoff,
                    )
                        .chain(),
                    (hold_and_throw, live::play_live_ball).chain(),
                    receive_throw,
                    return_to_spots,
                    release_bag_men,
                    set_for_situation,
                    cover_duel_throw,
                    carry_possessed_ball,
                    publish_controlled,
                    manual::publish_charge,
                )
                    .chain()
                    .in_set(FieldingChain)
                    .in_set(crate::game::GameplayOrder::Fielding)
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

#[cfg(test)]
#[path = "fielding.test.rs"]
mod tests;
