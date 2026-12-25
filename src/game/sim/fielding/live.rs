//! The defense on a live play: runners who are really on the basepaths
//! ([`rules::LiveRun`]), so a throw decides nothing by itself. The man with
//! the ball throws to a bag, runs to it, or runs a man down, and whoever
//! takes the throw holds the ball and does the same, until the umpires say
//! the play is over (`flow::basepaths`).
//!
//! What to do is the player's call under [`FieldingControl::Manual`], and
//! [`rules::LiveRun::defense_play`]'s for everyone else.

use super::*;

/// The furthest from the throw the man taking it can be: beyond this it
/// goes by him and is loose.
const TAKE_THROW_M: f32 = 3.0;
/// The longest a throw hangs waiting for the man covering to get there (s).
const LEAD_THE_MAN_SECS: f32 = 1.0;

/// Where the ball is, for the runners reading it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BallHands {
    /// In `man`'s glove; he is on his feet at `up_at`.
    Held { man: Entity, up_at: f32 },
    /// In the air to `to`, who has it at `arrive_at`.
    Thrown { to: Entity, arrive_at: f32 },
    /// Nobody has it; `chaser` is after it.
    Loose { chaser: Option<Entity> },
}

impl ActivePlay {
    /// Where the ball is right now.
    pub(crate) fn hands(&self) -> BallHands {
        match self.state {
            PlayState::Holding { holder, .. } => BallHands::Held {
                man: holder,
                up_at: self.up_at(holder),
            },
            PlayState::Relayed { to, arrive_at } => BallHands::Thrown { to, arrive_at },
            _ => BallHands::Loose {
                chaser: self.chaser(),
            },
        }
    }

    /// The bag `man` is covering, if any.
    pub(crate) fn bag_of(&self, man: Entity) -> Option<usize> {
        self.cover
            .iter()
            .find(|(_, e)| *e == man)
            .map(|(base, _)| *base)
    }

    /// How long the man with the ball takes to get rid of it: longer off
    /// the ground than with a throw he was set for.
    pub(crate) fn release_secs(&self, pace: &PaceTuning) -> f32 {
        if self.relayed {
            pace.relay_transfer_secs
        } else {
            pace.throw_transfer_secs
        }
    }
}

/// Everyone who can take a throw: the fielders and the pitcher.
type Men<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Transform, &'static mut MoveIntent),
    (Or<(With<Fielder>, With<Pitcher>)>, Without<Baseball>),
>;

/// The man with the ball on a live play, for a frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn play_live_ball(
    time: Res<Time>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    hands: DefenseHands,
    mut active: ResMut<ActivePlay>,
    mut ball_q: Query<(&mut Transform, &mut Velocity), With<Baseball>>,
    mut men: Men,
    grades: Query<&FielderGrades>,
    knocked: Query<(), With<crate::game::traffic::Knocked>>,
    mut reports: MessageWriter<LiveBallEvent>,
    mut commands: Commands,
) {
    let (
        Some(run),
        PlayState::Holding {
            holder, held_at, ..
        },
    ) = (play.live_run(), active.state)
    else {
        return;
    };
    if play.phase != Phase::InPlay {
        return;
    }
    let (Ok((mut ball_tf, mut ball_vel)), Ok((_, holder_tf, _))) =
        (ball_q.single_mut(), men.get(holder))
    else {
        return;
    };
    let from = glove_spot(holder_tf);
    ball_tf.translation = from;
    ball_vel.linvel = Vec3::ZERO;
    ball_vel.angvel = Vec3::ZERO;

    let now = time.elapsed_secs();
    let up_at = active.up_at(holder);
    let intent = hands.intent();
    let control = hands.control();
    let own_ball = control == FieldingControl::Manual;
    active.by_hand = own_ball;
    let released = match control {
        FieldingControl::Manual => Charge::follow(&mut active.charge, &intent, now, up_at),
        FieldingControl::Assisted if intent.action => Some((intent.aim, 0.0)),
        _ => None,
    };
    if now < up_at {
        return;
    }

    let pace = &ruleset.pace;
    let own = grades_of(&grades, holder);
    let release = active.release_secs(pace);
    let speed = chase_speed(&grades, holder, pace);
    // Who takes a throw to each bag, and how long until he is there.
    let taker = |base: usize| {
        let bag = cover_spot(&field, base);
        let secs = |e: Entity, at: Vec3| {
            (horizontal_distance(at, bag) - manual::BAG_TOUCH_M).max(0.0)
                / chase_speed(&grades, e, pace)
        };
        let free = |e: &Entity| *e != holder && !knocked.contains(*e);
        active
            .cover
            .iter()
            .find(|(b, e)| *b == base && free(e))
            .and_then(|(_, e)| men.get(*e).ok())
            .map(|(e, tf, _)| (e, secs(e, tf.translation)))
            .or_else(|| {
                men.iter()
                    .filter(|(e, ..)| free(e))
                    .map(|(e, tf, _)| (e, secs(e, tf.translation)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
            })
    };
    let eta = rules::BallEta {
        from: Vec3::new(from.x, 0.0, from.z),
        secs: release,
        speed: pace.throw_speed * own.arm_factor(),
    };
    let sensible = || {
        run.defense_play(
            &eta,
            speed,
            |base| taker(base).map_or(f32::INFINITY, |(_, secs)| secs),
            &field,
            pace,
        )
    };

    let aimed = released.and_then(|(aim, _)| rules::aimed_base(aim, &field));
    let next = if let Some(base) = aimed {
        rules::DefensePlay::Throw(base)
    } else if own_ball {
        match (released, sensible()) {
            // Let go with no bag picked: the sensible one, or second.
            (Some(_), rules::DefensePlay::Throw(base)) => rules::DefensePlay::Throw(base),
            (Some(_), _) => rules::DefensePlay::Throw(1.min(field.base_count() - 1)),
            // Nobody is playing this ball: play it for them.
            (None, play) if now - held_at >= manual::MANUAL_HOLD_SECS => play,
            (None, _) => return,
        }
    } else {
        // A player with Assisted fielding gets his moment to pick the throw,
        // off the first man to have it.
        let wait = if control == FieldingControl::Assisted && !active.relayed {
            pace.auto_throw_delay_secs
        } else {
            0.0
        };
        if now - held_at < wait {
            return;
        }
        sensible()
    };

    let base = match next {
        rules::DefensePlay::Throw(base) => base,
        rules::DefensePlay::RunTo(there) => {
            if let Ok((.., mut going)) = men.get_mut(holder) {
                going.target = Some(cap_inside_fence(there, &field, GROUND_FENCE_MARGIN));
                going.speed = speed;
            }
            return;
        }
        rules::DefensePlay::Hold => {
            if let Ok((.., mut going)) = men.get_mut(holder)
                && going.target.is_some()
            {
                going.target = None;
            }
            return;
        }
    };
    let bag = cover_pos(&field, base);
    let dist = horizontal_distance(from, bag);
    let Some((to, cover_secs)) = taker(base) else {
        return;
    };
    let (power, wild) = released.map_or((1.0, false), |(_, held)| manual::throw_power(held, dist));
    let straight = eta.secs + dist / (eta.speed * power);
    // A throw to a bag nobody has got to yet is led to him.
    let flight = straight.max(cover_secs.min(straight + LEAD_THE_MAN_SECS));

    let onward = Vec3::new(bag.x - from.x, 0.0, bag.z - from.z).normalize_or_zero();
    let aim = if wild {
        bag + onward * SAIL_PAST_M + Vec3::Y * SAIL_HIGH_M
    } else {
        cover_spot(&field, base) + Vec3::Y * 0.6
    };
    ball_vel.linvel = lob_velocity_in(from, aim, flight);
    commands
        .entity(holder)
        .insert(Playing::new(AnimClip::ThrowRelease));
    commands.entity(to).insert(Playing::new(AnimClip::GloveUp));
    reports.write(LiveBallEvent::Thrown {
        pos: from,
        base,
        race_time: play.since_contact(now),
        landed_secs: active.landed_at.unwrap_or(0.0),
        arm: own.arm_factor() * power,
        wild,
    });

    // The man who threw it goes back to the bag he was covering; the one
    // taking it goes to his.
    let back = active.bag_of(holder);
    if active.bag_of(to) != Some(base) {
        active.cover.retain(|(b, e)| *b != base && *e != to);
        active.cover.push((base, to));
    }
    for (man, spot) in [
        (holder, back.map(|b| cover_spot(&field, b))),
        (to, Some(cover_spot(&field, base))),
    ] {
        if let Ok((.., mut going)) = men.get_mut(man) {
            going.target = spot;
            going.speed = chase_speed(&grades, man, pace);
        }
    }
    active.state = if wild {
        // Over his head: whoever is nearest where it is going has to go and
        // get it (never the pitcher: he has no legs for a chase).
        let past = bag + onward * SAIL_PAST_M * 3.0;
        let next = men
            .iter()
            .filter(|(e, ..)| *e != holder && grades.contains(*e) && !knocked.contains(*e))
            .min_by(|a, b| {
                horizontal_distance(a.1.translation, past)
                    .total_cmp(&horizontal_distance(b.1.translation, past))
            })
            .map_or(holder, |(e, ..)| e);
        PlayState::Chasing {
            chaser: next,
            bounced: true,
        }
    } else {
        PlayState::Relayed {
            to,
            arrive_at: now + flight,
        }
    };
    active.relayed = !wild;
    active.possessor = None;
    active.charge = None;
}

/// Whether the man a throw is meant for can take it where it came down.
pub(super) fn can_take(man: Vec3, ball: Vec3) -> bool {
    horizontal_distance(man, ball) <= TAKE_THROW_M
}
