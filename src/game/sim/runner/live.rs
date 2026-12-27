//! The rigs of a live play ([`rules::LiveRun`]): each follows the man he
//! stands for along the basepath, slides where there is a play on him, and
//! leaves the field when he scores or is out. Like every runner rig they
//! decide nothing.

use super::*;
use crate::game::rules::{Fate, LiveRun, LiveRunner};

/// This rig is number `index` of the live run. `base` is the bag his rig
/// stood for before the play, to go back to if the ball lands foul.
#[derive(Component, Clone, Copy)]
pub(super) struct LiveRig {
    index: usize,
    base: Option<usize>,
}

/// How far ahead of him the rig aims: enough that he runs through his steps
/// instead of stopping at each.
const LOOK_AHEAD_M: f32 = 1.5;
/// A rig that has fallen behind his man makes it up this much faster per
/// metre, up to a limit.
const CATCH_UP_PER_M: f32 = 0.35;
const CATCH_UP_MAX: f32 = 0.6;

/// Gives every rig on the bases his place in the run.
#[allow(clippy::type_complexity)]
pub(super) fn cast_live_run(
    play: Res<Play>,
    runners: Query<(Entity, &Runner), (Without<LiveRig>, Without<Departed>)>,
    ghosts: Query<
        Entity,
        (
            With<BatterGhost>,
            Without<RunDelay>,
            Without<LiveRig>,
            Without<Departed>,
        ),
    >,
    cast: Query<&LiveRig>,
    mut commands: Commands,
) {
    let Some(run) = play.live_run().filter(|_| play.phase == Phase::InPlay) else {
        return;
    };
    let mut give = |entity: Entity, origin: Option<usize>| {
        let Some(index) = run.runners.iter().position(|r| r.origin == origin) else {
            return;
        };
        if cast.iter().any(|rig| rig.index == index) {
            return;
        }
        commands
            .entity(entity)
            .remove::<(BasePath, Breaking)>()
            .insert(LiveRig {
                index,
                base: origin,
            });
    };
    for (entity, runner) in &runners {
        give(entity, Some(runner.base));
    }
    for entity in &ghosts {
        give(entity, None);
    }
}

/// Where the rig following `man` runs next, a little ahead of him and never
/// round a corner he hasn't turned.
fn lead_point(man: &LiveRunner, field: &FieldSpec) -> Vec3 {
    let target = man.target();
    let ahead = |at: f32, leg: f32| at + LOOK_AHEAD_M / field.leg_len(leg as usize).max(1.0);
    let at = if target > man.at {
        let leg = man.at.floor();
        ahead(man.at, leg).min(leg + 1.0).min(target)
    } else if target < man.at {
        let leg = man.at.ceil() - 1.0;
        (2.0 * man.at - ahead(man.at, leg)).max(leg).max(target)
    } else {
        man.at
    };
    rules::path_pos(at, field) + Vec3::Y * RIG_Y
}

/// Keeps every cast rig with his man, and lets him go when his play is over.
#[allow(clippy::type_complexity)]
pub(super) fn follow_live_run(
    play: Res<Play>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    plays: Res<PlaysAt>,
    mut rigs: Query<(
        Entity,
        &LiveRig,
        &Transform,
        &mut MoveIntent,
        Option<&mut Runner>,
        Option<&Legs>,
        Option<&Playing>,
    )>,
    mut commands: Commands,
) {
    let run: Option<&LiveRun> = play.live_run();
    for (entity, rig, tf, mut intent, mut runner, l, playing) in &mut rigs {
        let Some(man) = run.and_then(|run| run.runners.get(rig.index)) else {
            // A foul ball: it never happened. Back to the bag he had.
            if let (Some(runner), Some(base)) = (runner.as_mut(), rig.base) {
                runner.base = base;
            }
            intent.target = None;
            commands.entity(entity).remove::<LiveRig>();
            continue;
        };
        let here = rules::path_pos(man.at, &field) + Vec3::Y * RIG_Y;
        match man.fate {
            Fate::Running => {}
            Fate::Scored | Fate::Out => {
                let (spot, speed) = if man.fate == Fate::Scored {
                    (home_pos(&field), DEAD_BALL_ADVANCE_SPEED)
                } else {
                    (walk_off_spot(&field, here), RETIRED_WALK_SPEED)
                };
                intent.target = None;
                commands
                    .entity(entity)
                    .remove::<(LiveRig, Runner, BatterGhost)>()
                    .insert((
                        BasePath {
                            waypoints: vec![spot],
                            next: 0,
                        },
                        DespawnAtPathEnd,
                        PathSpeed(speed),
                    ));
                continue;
            }
        }
        // The rig stands for the last bag his man touched.
        if man.touched > 0 {
            let base = man.touched - 1;
            if let Some(runner) = runner.as_mut() {
                if runner.base != base {
                    runner.base = base;
                }
            } else {
                commands
                    .entity(entity)
                    .remove::<(BatterGhost, DespawnAtPathEnd)>()
                    .insert(Runner { base });
            }
        }
        if play.phase != Phase::InPlay {
            // Called: the bases are the umpire's again ([`sync_runners`]).
            commands.entity(entity).remove::<LiveRig>();
            continue;
        }

        let to = lead_point(man, &field);
        let behind = (tf.translation - here).length();
        if (tf.translation - to).length() > 0.25 {
            intent.target = Some(to);
            intent.speed = ruleset.pace.runner_speed
                * legs(l)
                * (1.0 + (behind * CATCH_UP_PER_M).min(CATCH_UP_MAX));
        } else if man.at == man.target() && intent.target.is_some() {
            intent.target = None;
        }

        // A play on him: he goes in on the ground (never up the line into
        // first).
        let bag = field.bag(man.goal.saturating_sub(1)) + Vec3::Y * RIG_Y;
        let left = (tf.translation - bag).length();
        let forward = man.goal as f32 > man.at;
        let played_on = man.goal > 0 && plays.0.contains(&(man.goal - 1));
        let clip = if forward {
            AnimClip::Slide
        } else {
            AnimClip::Dive
        };
        if played_on
            && (0.5..SLIDE_RANGE).contains(&left)
            && !(forward && man.goal == 1)
            && playing.is_none_or(|p| p.clip != clip)
        {
            commands.entity(entity).insert(Playing::new(clip));
        }
    }
}
