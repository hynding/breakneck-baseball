//! InPlay: the ball is live — turning the fielding simulation's physical
//! reports into the umpire's call, and translating a decided rule result
//! into a banner.

use bevy::prelude::*;

use crate::game::ScoreBoard;
use crate::game::ball::{Baseball, WallBangEvent};
use crate::game::input::{Controllers, Intents};
use crate::game::rules::{self, Bases, BattingOrder, Outcome};
use crate::game::settings::{RunningControl, Settings, running_for};
use crate::game::variant::{FieldSpec, Ruleset};

use super::result::end_pitch;
use super::umpire::Umpire;
use super::{BannerTone, LiveBallEvent, Phase, Play, PlayBanner, ResultBeat};

/// Backstop on a decided throw still in the air: if the settle report never
/// arrives (a dropped relay edge case), the pending call is announced after
/// this many seconds so the game can never hang on presentation.
// A ~27 m/s throw crosses the diamond in about a second; 2 s covers a relay
// with margin, where the old 4 s let a missed Settled hold a decided call in
// silence (TODO 95).
const THROW_SETTLE_CAP: f32 = 2.0;

/// The offense's send-the-runner gesture: the same held-Down read the live
/// runner call uses ([`rules::runner_call_from_aim`]), so leads, steals, and
/// send-the-batter share one stick convention.
pub(super) fn wants_send(aim: Vec2) -> bool {
    rules::runner_call_from_aim(aim) == rules::RunnerCall::Send
}

/// Refreshes the batting side's calls on the live ball
/// ([`Play::runner_orders`]) until the play is called. The batter's call is
/// the held stick, read every frame as it always was (Down sends, Up
/// holds) — for the CPU too, whose aim is its call. A human offense's lead
/// runner is sent by the running-game button (also: tag up on a fly) and
/// held by the manager's call; under [`RunningControl::Manual`] he holds
/// until sent, and under [`RunningControl::Auto`] neither the stick nor the
/// buttons call anything. The CPU's lead runner always makes his own read.
pub(super) fn latch_runner_orders(
    mut play: ResMut<Play>,
    intents: Res<Intents>,
    score: Res<ScoreBoard>,
    controllers: Res<Controllers>,
    settings: Option<Res<Settings>>,
    mut banner: MessageWriter<PlayBanner>,
) {
    // (Live runners take their orders one by one: `basepaths`.)
    if play.phase != Phase::InPlay || play.resolved || play.live.run.is_some() {
        return;
    }
    let team = score.batting_team();
    let intent = intents.get(team);
    let mode = running_for(team, &controllers, settings.as_deref());
    let batter = match mode {
        Some(RunningControl::Auto) => rules::RunnerCall::Neutral,
        _ => rules::runner_call_from_aim(intent.aim),
    };
    let lead = match mode {
        None | Some(RunningControl::Auto) => rules::RunnerCall::Neutral,
        Some(control) => {
            let pressed = if intent.secondary {
                Some(rules::RunnerCall::Send)
            } else if intent.tactic {
                Some(rules::RunnerCall::Hold)
            } else {
                None
            };
            if let Some(call) = pressed
                && play.live.lead_choice != Some(call)
            {
                play.live.lead_choice = Some(call);
                let text = match call {
                    rules::RunnerCall::Send => "RUNNER SENT",
                    _ => "RUNNER HOLDS",
                };
                banner.write(PlayBanner::new(text, BannerTone::Info));
            }
            play.live.lead_choice.unwrap_or(match control {
                RunningControl::Manual => rules::RunnerCall::Hold,
                _ => rules::RunnerCall::Neutral,
            })
        }
    };
    let orders = rules::RunnerOrders { batter, lead };
    if play.live.orders != orders {
        play.live.orders = orders;
    }
}

/// Ticks the play clock. Resolved plays (home runs, or anything already
/// called by [`resolve_live_play`]) move on to the result pause when the
/// timer runs out; unresolved plays are force-called by `resolve_live_play`,
/// and a decided-but-unannounced throw waits there too (the announcement is
/// what flips the phase).
pub(super) fn in_play(mut play: ResMut<Play>, time: Res<Time>, rules: Res<Ruleset>) {
    if play.phase != Phase::InPlay {
        return;
    }
    play.timer.tick(time.delta());
    if play.resolved && play.live.pending_call.is_none() && play.timer.is_finished() {
        end_pitch(&mut play, &rules.pace, ResultBeat::InPlay);
    }
}

/// Turns the fielding simulation's physical reports into the umpire's call.
/// This is where a live ball actually becomes an out, a hit, or a foul —
/// seconds after contact, from what really happened on the grass.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_live_play(
    time: Res<Time>,
    mut events: MessageReader<LiveBallEvent>,
    mut play: ResMut<Play>,
    rules_res: Res<Ruleset>,
    field: Res<FieldSpec>,
    mut score: ResMut<ScoreBoard>,
    mut bases: ResMut<Bases>,
    mut order: ResMut<BattingOrder>,
    mut banner: MessageWriter<PlayBanner>,
    ball_q: Query<&Transform, With<Baseball>>,
) {
    if play.phase != Phase::InPlay {
        events.clear();
        return;
    }
    // Live runners: the play isn't called off a report, except that a ball
    // down foul is a foul.
    if play.live.run.is_some() {
        let foul = events
            .read()
            .any(|ev| matches!(*ev, LiveBallEvent::Landed { pos } if !rules::is_fair(pos, &field)));
        if !foul
            || !play
                .live
                .run
                .as_ref()
                .is_some_and(rules::LiveRun::in_the_air)
        {
            return;
        }
        play.live.run = None;
        call_foul(
            &mut play,
            &rules_res,
            &mut score,
            &mut bases,
            &mut order,
            &mut banner,
        );
        return;
    }
    // A decided throw still in the air: the umpire's call is made, but the
    // announcement waits for the ball to arrive (fielding's Settled report),
    // with the flight cap as a backstop — bang-bang plays look bang-bang.
    if play.resolved {
        let arrived = events.read().any(|ev| matches!(ev, LiveBallEvent::Settled));
        if play.live.pending_call.is_some() && (arrived || play.timer.is_finished()) {
            let outcome = play.live.pending_call.take().unwrap();
            let batter = score.batting_team();
            Umpire::new(&mut score, &mut bases, &rules_res, &mut banner).resolve_contact(
                outcome,
                play.duel.armed,
                play.live.bunted,
            );
            if outcome != Outcome::Foul {
                order.advance(batter);
            }
            play.live.last_outcome = Some(outcome);
            end_pitch(&mut play, &rules_res.pace, beat_for(outcome));
        }
        return;
    }

    // `None` = foul ball; `Some(outcome)` = a completed play.
    let mut resolution: Option<Option<Outcome>> = None;
    for ev in events.read() {
        resolution = match *ev {
            LiveBallEvent::Caught { pos, arm } => {
                let kind = rules::resolve_catch(
                    pos,
                    &bases,
                    score.outs,
                    play.runners_going(),
                    play.runner_orders().lead,
                    &field,
                    &rules_res.with_arm(arm),
                );
                let outcome = Outcome::Out(kind);
                if matches!(
                    kind,
                    rules::OutKind::Fly {
                        tag: rules::TagUp::Scores | rules::TagUp::ThrownOut,
                        ..
                    }
                ) {
                    // A runner tags from third: the outfielder's throw home
                    // is in the air, and the play at the plate is announced
                    // when it arrives — like any decided throw.
                    play.live.pending_call = Some(outcome);
                    play.resolved = true;
                    play.timer = Timer::from_seconds(THROW_SETTLE_CAP + 1.0, TimerMode::Once);
                    return;
                }
                Some(Some(outcome))
            }
            LiveBallEvent::Landed { pos } if !rules::is_fair(pos, &field) => Some(None),
            // A fair bounce just keeps the play alive.
            LiveBallEvent::Landed { .. } => continue,
            LiveBallEvent::Settled => continue,
            LiveBallEvent::Thrown {
                pos,
                base,
                race_time,
                landed_secs,
                arm,
                wild,
            } => {
                let outcome = rules::resolve_thrown(
                    pos,
                    race_time,
                    landed_secs,
                    base,
                    &bases,
                    play.runners_going(),
                    score.outs,
                    play.runner_orders(),
                    &field,
                    &rules_res.with_arm(arm),
                );
                let outcome = if wild {
                    rules::overthrown(outcome, field.base_count())
                } else {
                    outcome
                };
                // The race is decided the moment the ball leaves the hand —
                // but the play stays visually alive until it lands in the
                // glove: the throw flies, the batter rounds the bases, and
                // only then is the call announced.
                play.live.pending_call = Some(outcome);
                play.resolved = true;
                play.timer = Timer::from_seconds(THROW_SETTLE_CAP, TimerMode::Once);
                return;
            }
        };
        break;
    }
    // Play clock expired with the ball still loose: call it from where the
    // ball is right now.
    if resolution.is_none() && play.timer.is_finished() {
        let pos = ball_q.single().map(|t| t.translation).unwrap_or(Vec3::ZERO);
        let t = time.elapsed_secs() - play.live.contact_at;
        resolution = Some(if rules::is_fair(pos, &field) {
            Some(if rules_res.counts.peg_outs {
                // Yard rules: the same peg race a throw would have run.
                rules::resolve_peg(pos, t, &bases, play.runners_going(), &field, &rules_res).outcome
            } else {
                rules::resolve_gathered(pos, t, &bases, &field, &rules_res)
            })
        } else {
            None
        });
    }
    let Some(resolved) = resolution else {
        return;
    };

    let Some(outcome) = resolved else {
        call_foul(
            &mut play,
            &rules_res,
            &mut score,
            &mut bases,
            &mut order,
            &mut banner,
        );
        return;
    };
    let batter = score.batting_team();
    let going = play.duel.armed;
    Umpire::new(&mut score, &mut bases, &rules_res, &mut banner).resolve_contact(
        outcome,
        going,
        play.live.bunted,
    );
    order.advance(batter);
    play.live.last_outcome = Some(outcome);
    end_pitch(&mut play, &rules_res.pace, beat_for(outcome));
}

/// The ball came down foul: a strike, or strike three on a bunt.
fn call_foul(
    play: &mut Play,
    rules_res: &Ruleset,
    score: &mut ScoreBoard,
    bases: &mut Bases,
    order: &mut BattingOrder,
    banner: &mut MessageWriter<PlayBanner>,
) {
    let batter = score.batting_team();
    let last_strike = score.strikes + 1 >= rules_res.counts.strikes_per_out;
    let mut umpire = Umpire::new(score, bases, rules_res, banner);
    // A bunt rolled foul with two strikes is strike three (per
    // docs/BASEBALL.md, "Bunts and intentional walks").
    let beat = if play.live.bunted && last_strike {
        play.pitch.last_strike_call = Some(umpire.add_strike(true, false));
        order.advance(batter);
        ResultBeat::Strikeout
    } else {
        umpire.resolve_contact(Outcome::Foul, play.duel.armed, play.live.bunted);
        ResultBeat::Foul
    };
    play.live.last_outcome = Some(Outcome::Foul);
    end_pitch(play, &rules_res.pace, beat);
}

/// A batted ball's call lands in the foul beat or the live-play beat.
fn beat_for(outcome: Outcome) -> ResultBeat {
    if outcome == Outcome::Foul {
        ResultBeat::Foul
    } else {
        ResultBeat::InPlay
    }
}

/// A live ball caroms off the wall: one excited call per play. Resolved
/// plays (a rare home run clipping the top of the wall) stay silent — the
/// call was already made.
pub(super) fn announce_wall_bang(
    mut bangs: MessageReader<WallBangEvent>,
    mut play: ResMut<Play>,
    mut banner: MessageWriter<PlayBanner>,
) {
    let banged = bangs.read().next().is_some();
    if banged && play.phase == Phase::InPlay && !play.resolved && !play.live.wall_called {
        play.live.wall_called = true;
        banner.write(PlayBanner::new("OFF THE WALL!", BannerTone::Good));
    }
}
