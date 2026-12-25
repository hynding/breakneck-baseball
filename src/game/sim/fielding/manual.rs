//! The hands-on half of the defense: what a human fielder can do that the
//! automatic one doesn't. All of it is driven by the same `Intents` every
//! device feeds, and none of it exists for a CPU defense.
//!
//! - **Dive and leap** (Assisted and Manual): action while chasing, when the
//!   ball will pass close by but out of ordinary reach ([`start_lunge`]). A
//!   dive slides him along the grass with a longer reach, a leap takes him up
//!   for a ball over his head. Either way he is down for a moment after, and
//!   can't be steered or throw until he is up.
//! - **Holding the ball** (Manual): the holder runs where the stick points
//!   and nobody throws for him until [`MANUAL_HOLD_SECS`] is up
//!   ([`steer_holder`]). Stepping on a bag with a force on is the out
//!   ([`super::hold_and_throw`]).
//! - **Charged throws** (Manual): press starts the throw, release lets it go
//!   ([`Charge`]). Held a beat it is a harder throw; held too long, a long
//!   one is wild ([`throw_power`]).
//! - **The cutoff man** (Assisted and Manual): the switch button throws to
//!   the man in the line instead of a bag ([`throw_to_cutoff`]).

use bevy::ecs::system::SystemParam;

use super::*;

/// How far ahead a lunge reads the ball's path.
const LUNGE_LOOK_SECS: f32 = 0.6;
/// A dive carries him this fast for this long…
const DIVE_SPEED: f32 = 7.5;
const DIVE_SLIDE_SECS: f32 = 0.35;
/// …his glove reaches this far while it lasts…
const DIVE_ACTIVE_SECS: f32 = 0.5;
const DIVE_CATCH_REACH: f32 = 1.9;
const DIVE_GATHER_REACH: f32 = 1.6;
/// …and he is back on his feet this long after leaving them.
const DIVE_UP_SECS: f32 = 1.1;
/// A leap gets the glove this high, for a ball this close, and he has
/// landed and is set to throw this long after.
const LEAP_HEIGHT: f32 = 3.5;
const LEAP_REACH: f32 = 1.5;
const LEAP_UP_SECS: f32 = 0.6;
/// A press with the ball passing further away than this is no dive: he
/// would only be lying down. A manual fielder may try a longer one.
const ASSISTED_DIVE_MAX_M: f32 = 4.5;
const MANUAL_DIVE_MAX_M: f32 = 7.0;

/// Manual fielding: how long the holder keeps the ball before the throw is
/// made for him, so a player who walks away doesn't stop the game.
pub(super) const MANUAL_HOLD_SECS: f32 = 4.0;
/// How close to a bag's centre counts as a foot on it.
pub(super) const BAG_TOUCH_M: f32 = 0.9;
/// A throw held this long is a hard one: [`HARD_ARM`] times his arm.
const HARD_SECS: f32 = 0.30;
const HARD_ARM: f32 = 1.25;
/// Held past this he overthrows it, if it has any distance to go.
const WILD_SECS: f32 = 0.60;
const WILD_MIN_DIST: f32 = 18.0;
/// Nobody holds it longer than this: the throw goes.
const CHARGE_CAP_SECS: f32 = 0.9;

/// The cutoff man is somewhere between these distances from the thrower.
const CUTOFF_MIN_M: f32 = 12.0;
const CUTOFF_MAX_M: f32 = 60.0;

/// The defense's side of the controls, in one bundle: whose turn it is to
/// field, how they field, and what their thumbs are doing.
#[derive(SystemParam)]
pub(super) struct DefenseHands<'w> {
    pub score: Res<'w, ScoreBoard>,
    controllers: Res<'w, Controllers>,
    settings: Option<Res<'w, Settings>>,
    intents: Res<'w, Intents>,
}

impl DefenseHands<'_> {
    /// How the fielding team fields ([`FieldingControl::Auto`] for a CPU).
    pub fn control(&self) -> FieldingControl {
        defense_control(&self.score, &self.controllers, self.settings.as_deref())
    }

    /// What the fielding team is pressing.
    pub fn intent(&self) -> TeamIntent {
        self.intents.get(self.score.fielding_team())
    }
}

/// A fielder off his feet for the ball.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lunge {
    pub man: Entity,
    pub kind: LungeKind,
    at: f32,
    dir: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LungeKind {
    Dive,
    Leap,
}

impl Lunge {
    /// When he is back on his feet.
    pub fn up_at(&self) -> f32 {
        self.at
            + match self.kind {
                LungeKind::Dive => DIVE_UP_SECS,
                LungeKind::Leap => LEAP_UP_SECS,
            }
    }

    /// How far (catch, gather) and how high his glove reaches at `now`:
    /// longer or higher than usual while the lunge lasts, nothing at all
    /// while he is getting up.
    pub fn reach(&self, now: f32) -> Reach {
        let since = now - self.at;
        match self.kind {
            LungeKind::Dive if since <= DIVE_ACTIVE_SECS => Reach {
                catch: DIVE_CATCH_REACH,
                gather: DIVE_GATHER_REACH,
                height: CATCH_HEIGHT,
            },
            LungeKind::Leap if since <= DIVE_ACTIVE_SECS => Reach {
                catch: LEAP_REACH,
                gather: REACH,
                height: LEAP_HEIGHT,
            },
            _ => Reach {
                catch: 0.0,
                gather: 0.0,
                height: 0.0,
            },
        }
    }
}

/// What a fielder's glove covers this frame (m).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reach {
    /// Horizontal reach for a ball in the air.
    pub catch: f32,
    /// Horizontal reach for a ball on the ground.
    pub gather: f32,
    /// How high he can take a ball in the air.
    pub height: f32,
}

impl Reach {
    /// On his feet.
    pub const STANDING: Reach = Reach {
        catch: 1.2,
        gather: REACH,
        height: CATCH_HEIGHT,
    };
}

/// What a press of action does for a fielder at `man` moving at `man_vel`,
/// with the ball at `ball` moving at `ball_vel`: a leap for a ball about to
/// go over his head, a dive for one about to go by, or nothing — it is
/// coming right to him, or it is nowhere near him. `aim` is the way he is
/// steering (world, zero when he isn't).
pub(super) fn read_lunge(
    ball: Vec3,
    ball_vel: Vec3,
    man: Vec3,
    man_vel: Vec3,
    aim: Vec3,
    max_dive: f32,
) -> Option<(LungeKind, Vec3)> {
    const STEPS: u32 = 24;
    let ball_at = |t: f32| {
        let y = ball.y + ball_vel.y * t - 0.5 * rules::GRAVITY * t * t;
        let p = ball + ball_vel * t;
        Vec3::new(p.x, y.max(0.0), p.z)
    };
    let mut closest = (f32::MAX, 0.0);
    for i in 0..=STEPS {
        let t = LUNGE_LOOK_SECS * i as f32 / STEPS as f32;
        let b = ball_at(t);
        // He has it anyway if he keeps running.
        if horizontal_distance(b, man + man_vel * t) <= REACH && b.y < CATCH_HEIGHT {
            return None;
        }
        let d = horizontal_distance(b, man);
        if d < closest.0 {
            closest = (d, t);
        }
    }
    let (d, t) = closest;
    let there = ball_at(t);
    if d <= LEAP_REACH && there.y >= CATCH_HEIGHT {
        return (there.y <= LEAP_HEIGHT).then_some((LungeKind::Leap, Vec3::ZERO));
    }
    if d > max_dive || there.y >= CATCH_HEIGHT {
        return None;
    }
    let to_ball = Vec3::new(there.x - man.x, 0.0, there.z - man.z).normalize_or_zero();
    // A stick pointed roughly at the ball dives at the ball; pointed
    // anywhere else, he goes where he was told.
    let dir = if aim == Vec3::ZERO || aim.dot(to_ball) > 0.5 {
        to_ball
    } else {
        aim
    };
    Some((LungeKind::Dive, dir))
}

/// Action while chasing: the controlled fielder leaves his feet.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_lunge(
    time: Res<Time>,
    play: Res<Play>,
    hands: DefenseHands,
    mut active: ResMut<ActivePlay>,
    ball_q: Query<(&Transform, &Velocity), With<Baseball>>,
    fielders: Query<(&Transform, &MoveIntent), With<Fielder>>,
    mut commands: Commands,
) {
    let PlayState::Chasing { chaser, .. } = active.state else {
        return;
    };
    let intent = hands.intent();
    if play.phase != Phase::InPlay || !intent.action || active.lunge.is_some() {
        return;
    }
    let max_dive = match hands.control() {
        FieldingControl::Auto => return,
        FieldingControl::Assisted => ASSISTED_DIVE_MAX_M,
        FieldingControl::Manual => MANUAL_DIVE_MAX_M,
    };
    let (Ok((ball_tf, ball_vel)), Ok((tf, going))) = (ball_q.single(), fielders.get(chaser)) else {
        return;
    };
    let run = going.target.map_or(Vec3::ZERO, |to| {
        let way = to - tf.translation;
        Vec3::new(way.x, 0.0, way.z).normalize_or_zero() * going.speed
    });
    let Some((kind, dir)) = read_lunge(
        ball_tf.translation,
        ball_vel.linvel,
        tf.translation,
        run,
        world_aim(intent.aim),
        max_dive,
    ) else {
        return;
    };
    commands.entity(chaser).insert(Playing::new(match kind {
        LungeKind::Dive => AnimClip::Dive,
        LungeKind::Leap => AnimClip::Leap,
    }));
    active.lunge = Some(Lunge {
        man: chaser,
        kind,
        at: time.elapsed_secs(),
        dir,
    });
}

/// Moves a lunging fielder: along his dive, then nowhere until he is up.
/// Runs after everything else that steers him, so nothing else does.
pub(super) fn carry_lunge(
    time: Res<Time>,
    field: Res<FieldSpec>,
    mut active: ResMut<ActivePlay>,
    mut fielders: Query<(&Transform, &mut MoveIntent), With<Fielder>>,
) {
    let Some(lunge) = active.lunge else {
        return;
    };
    let now = time.elapsed_secs();
    if now >= lunge.up_at() {
        active.lunge = None;
        return;
    }
    let Ok((tf, mut intent)) = fielders.get_mut(lunge.man) else {
        return;
    };
    if lunge.kind == LungeKind::Dive && now - lunge.at < DIVE_SLIDE_SECS {
        intent.target = Some(cap_inside_fence(
            tf.translation + lunge.dir * 2.0,
            &field,
            GROUND_FENCE_MARGIN,
        ));
        intent.speed = DIVE_SPEED;
    } else if intent.target.is_some() {
        intent.target = None;
    }
}

/// The stick as a direction on the grass (zero inside the dead zone).
pub(super) fn world_aim(aim: Vec2) -> Vec3 {
    if aim.length() < rules::AIM_DEADZONE {
        return Vec3::ZERO;
    }
    Vec3::new(rules::aim_to_world_x(aim.x), 0.0, aim.y).normalize_or_zero()
}

/// Whether a player with Manual fielding holds this ball: his to keep, run
/// with and throw. A tag-up throw home is already decided, and a peg-out
/// yard has its own throw.
pub(super) fn holds_manually(control: FieldingControl, tag_throw: bool, rules: &Ruleset) -> bool {
    control == FieldingControl::Manual && !tag_throw && !rules.counts.peg_outs
}

/// Manual fielding: the man with the ball runs where the stick points,
/// until the player starts a throw — then he plants, and the stick picks
/// the base.
#[allow(clippy::too_many_arguments)]
pub(super) fn steer_holder(
    play: Res<Play>,
    hands: DefenseHands,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    active: Res<ActivePlay>,
    mut fielders: Query<(&Transform, &mut MoveIntent), Or<(With<Fielder>, With<Pitcher>)>>,
    grades: Query<&FielderGrades>,
) {
    let PlayState::Holding {
        holder, tag_throw, ..
    } = active.state
    else {
        return;
    };
    if play.phase != Phase::InPlay || !holds_manually(hands.control(), tag_throw, &ruleset) {
        return;
    }
    let Ok((tf, mut intent)) = fielders.get_mut(holder) else {
        return;
    };
    let dir = world_aim(hands.intent().aim);
    if dir == Vec3::ZERO || active.charge.is_some() || hands.intent().action {
        if intent.target.is_some() {
            intent.target = None;
        }
        return;
    }
    intent.target = Some(cap_inside_fence(
        tf.translation + dir * 4.0,
        &field,
        GROUND_FENCE_MARGIN,
    ));
    intent.speed = chase_speed(&grades, holder, &ruleset.pace);
}

/// A throw being wound up: from the press to the release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Charge {
    since: f32,
    /// The last way the stick pointed while it was held.
    aim: Vec2,
    /// How long it was held, once let go (he may still be getting up).
    released: Option<f32>,
}

/// What `secs` of holding the button puts on a throw of `dist` metres:
/// the arm multiple, and whether it gets away from him.
pub(super) fn throw_power(secs: f32, dist: f32) -> (f32, bool) {
    if secs < HARD_SECS {
        (1.0, false)
    } else {
        (HARD_ARM, secs > WILD_SECS && dist > WILD_MIN_DIST)
    }
}

impl Charge {
    /// Follows the button for a frame. Returns the finished throw's aim and
    /// how long it was held, the frame it goes: on release, or once `up_at`
    /// (still on the ground from a dive) has passed.
    pub fn follow(
        charge: &mut Option<Charge>,
        intent: &TeamIntent,
        now: f32,
        up_at: f32,
    ) -> Option<(Vec2, f32)> {
        let pressed = charge.is_none() && intent.action;
        if pressed {
            *charge = Some(Charge {
                since: now.max(up_at),
                aim: Vec2::ZERO,
                released: None,
            });
        }
        let c = charge.as_mut()?;
        if c.released.is_none() {
            // (Not on the way out: a thumb coming off the button is off the
            // stick too, or already steering again.)
            if (pressed || intent.action_held) && intent.aim.length() >= rules::AIM_DEADZONE {
                c.aim = intent.aim;
            }
            let held = (now - c.since).max(0.0);
            if !intent.action_held || held >= CHARGE_CAP_SECS {
                c.released = Some(held);
            }
        }
        let held = c.released?;
        if now < up_at {
            return None;
        }
        let aim = c.aim;
        *charge = None;
        Some((aim, held))
    }

    /// How far along the windup is at `now`.
    fn stage(&self, now: f32) -> ThrowCharge {
        let held = self.released.unwrap_or((now - self.since).max(0.0));
        if held < HARD_SECS {
            ThrowCharge::Winding(held / HARD_SECS)
        } else if held <= WILD_SECS {
            ThrowCharge::Hard
        } else {
            ThrowCharge::Wild
        }
    }
}

/// How far along a manual throw's windup is — the control ring shows it.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub enum ThrowCharge {
    #[default]
    None,
    /// Held, not yet a hard throw: how far to one, 0..1.
    Winding(f32),
    /// Let go now: a hard throw.
    Hard,
    /// Held too long: a long throw will get away.
    Wild,
}

/// Publishes [`ThrowCharge`] for the control ring.
pub(super) fn publish_charge(
    time: Res<Time>,
    active: Res<ActivePlay>,
    mut shown: ResMut<ThrowCharge>,
) {
    let holding = matches!(active.state, PlayState::Holding { .. });
    let stage = active
        .charge
        .filter(|_| holding)
        .map_or(ThrowCharge::None, |c| c.stage(time.elapsed_secs()));
    shown.set_if_neq(stage);
}

/// The man to hit with a throw in from `from`: a team mate nearer the plate,
/// in the line to second (nobody when the holder is already in close).
pub(super) fn cutoff_man(
    from: Vec3,
    field: &FieldSpec,
    others: impl Iterator<Item = (Entity, Vec3)>,
) -> Option<Entity> {
    let depth = |p: Vec3| Vec2::new(p.x, p.z).length();
    let mid = (from + cover_pos(field, 1.min(field.base_count() - 1))) * 0.5;
    others
        .filter(|(_, p)| {
            let d = horizontal_distance(from, *p);
            (CUTOFF_MIN_M..=CUTOFF_MAX_M).contains(&d) && depth(*p) + 5.0 < depth(from)
        })
        .min_by(|a, b| horizontal_distance(a.1, mid).total_cmp(&horizontal_distance(b.1, mid)))
        .map(|(e, _)| e)
}

/// The switch button with the ball in hand: throw it to the cutoff man, who
/// then has it to throw on. The clock runs the whole way: his throw is
/// raced from when he really has the ball.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn throw_to_cutoff(
    time: Res<Time>,
    play: Res<Play>,
    hands: DefenseHands,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(&Transform, &mut Velocity), With<Baseball>>,
    fielders: Query<(Entity, &Transform), (With<Fielder>, Without<Baseball>)>,
    mut intents: Query<&mut MoveIntent, With<Fielder>>,
    grades: Query<&FielderGrades>,
    knocked: Query<(), With<crate::game::traffic::Knocked>>,
    mut commands: Commands,
) {
    let PlayState::Holding {
        holder, tag_throw, ..
    } = active.state
    else {
        return;
    };
    let now = time.elapsed_secs();
    if play.phase != Phase::InPlay
        || tag_throw
        || ruleset.counts.peg_outs
        || !hands.intent().tactic
        || hands.control() == FieldingControl::Auto
        || now < active.up_at(holder)
    {
        return;
    }
    let Ok((ball_tf, mut ball_vel)) = ball_q.single_mut() else {
        return;
    };
    let from = ball_tf.translation;
    let Some(to) = cutoff_man(
        from,
        &field,
        fielders
            .iter()
            .filter(|(e, _)| *e != holder && !knocked.contains(*e))
            .map(|(e, tf)| (e, tf.translation)),
    ) else {
        return;
    };
    let Ok((_, to_tf)) = fielders.get(to) else {
        return;
    };
    let glove = glove_spot(to_tf);
    let arm = grades_of(&grades, holder).arm_factor();
    let flight = ruleset.pace.throw_transfer_secs
        + horizontal_distance(from, glove) / (ruleset.pace.throw_speed * arm);
    ball_vel.linvel = lob_velocity_in(from, glove, flight);
    ball_vel.angvel = Vec3::ZERO;
    for man in [holder, to] {
        if let Ok(mut intent) = intents.get_mut(man) {
            intent.target = None;
        }
    }
    commands
        .entity(holder)
        .insert(Playing::new(AnimClip::ThrowRelease));
    commands.entity(to).insert(Playing::new(AnimClip::GloveUp));
    active.state = PlayState::Relayed {
        to,
        arrive_at: now + flight,
    };
    active.possessor = None;
    active.charge = None;
    active.relayed = true;
}

/// The cutoff man has it: he holds it like anyone who fielded it, on the
/// clock as it now stands.
pub(super) fn receive_cutoff(
    time: Res<Time>,
    play: Res<Play>,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(Entity, &mut Transform, &mut Velocity), With<Baseball>>,
    fielders: FielderSpots,
    mut reports: MessageWriter<LiveBallEvent>,
    mut commands: Commands,
) {
    let PlayState::Relayed { to, arrive_at } = active.state else {
        return;
    };
    let now = time.elapsed_secs();
    if play.phase != Phase::InPlay || now < arrive_at {
        return;
    }
    let (Ok((ball, mut ball_tf, mut ball_vel)), Ok((_, tf))) =
        (ball_q.single_mut(), fielders.get(to))
    else {
        active.state = PlayState::Done;
        return;
    };
    if play.live_run().is_some() {
        if !live::can_take(tf.translation, ball_tf.translation) {
            // It got there before he did, and went by: he goes after it.
            active.state = PlayState::Chasing {
                chaser: to,
                bounced: true,
            };
            active.relayed = false;
            return;
        }
        reports.write(LiveBallEvent::Settled);
    }
    ball_tf.translation = glove_spot(tf);
    ball_vel.linvel = Vec3::ZERO;
    ball_vel.angvel = Vec3::ZERO;
    commands.entity(ball).remove::<InFlight>();
    active.possessor = Some(to);
    active.state = PlayState::Holding {
        holder: to,
        held_at: now,
        race_time: play.since_contact(now),
        tag_throw: false,
    };
}

#[cfg(test)]
#[path = "manual.test.rs"]
mod tests;
