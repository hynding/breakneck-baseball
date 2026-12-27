//! InPlay with live runners: when a player fields or runs the bases by hand
//! ([`FieldingControl::Manual`] / [`RunningControl::Manual`]), a batted ball
//! is not called off the throw. The runners are really out there
//! ([`rules::LiveRun`]), and the play is over when the ball and the runners
//! have stopped.
//!
//! This module owns the clockwork: it opens the run on contact, feeds it
//! what the fielding simulation is doing with the ball, takes the player's
//! calls to his runners, and applies the result. The rules themselves are
//! pure and live in `core/rules/live_run.rs`; the rigs only mirror them
//! (`runner::live`). Every other game (and every CPU game, so the measured
//! balance) keeps the race model in [`super::live`].

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

use crate::game::ScoreBoard;
use crate::game::ball::Baseball;
use crate::game::fielding::{ActivePlay, BallHands};
use crate::game::input::{Controllers, Intents};
use crate::game::player::{Fielder, Pitcher};
use crate::game::rules::{self, BallEta, Bases, BattingOrder, LiveBall, LiveCall, RunnerCall};
use crate::game::settings::{FieldingControl, RunningControl, Settings, fielding_for, running_for};
use crate::game::variant::{FieldSpec, Ruleset};

use super::result::end_pitch;
use super::umpire::Umpire;
use super::{BallInPlayEvent, BannerTone, LiveBallEvent, Phase, Play, PlayBanner, ResultBeat};

/// A live play is called as it stands after this long, whatever is going on.
const LIVE_RUN_CAP_SECS: f32 = 25.0;

/// Who is playing, and how.
#[derive(SystemParam)]
pub(super) struct Sides<'w> {
    score: Res<'w, ScoreBoard>,
    controllers: Res<'w, Controllers>,
    settings: Option<Res<'w, Settings>>,
}

impl Sides<'_> {
    /// How the batting side's player runs (`None` for a CPU).
    fn running(&self) -> Option<RunningControl> {
        running_for(
            self.score.batting_team(),
            &self.controllers,
            self.settings.as_deref(),
        )
    }

    fn fielding(&self) -> FieldingControl {
        fielding_for(
            self.score.fielding_team(),
            &self.controllers,
            self.settings.as_deref(),
        )
    }
}

/// Opens the live run on contact, if either side plays it by hand. Peg-out
/// yards keep their own rules: nobody covers a bag there.
pub(super) fn open_live_run(
    mut hits: MessageReader<BallInPlayEvent>,
    mut play: ResMut<Play>,
    sides: Sides,
    bases: Res<Bases>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
) {
    let Some(hit) = hits.read().last() else {
        return;
    };
    let by_hand = sides.fielding() == FieldingControl::Manual
        || sides.running() == Some(RunningControl::Manual);
    let live = matches!(hit.kind, rules::ContactKind::Live { .. });
    play.live.run = (by_hand && live && !ruleset.counts.peg_outs).then(|| {
        rules::LiveRun::new(
            &bases,
            sides.score.outs,
            ruleset.counts.outs_per_half,
            play.duel.armed,
            hit.contact_class,
            rules::walk_off_needed(&sides.score, &ruleset),
            &field,
            &ruleset.pace,
        )
    });
    if play.live.run.is_some() {
        play.timer = Timer::from_seconds(LIVE_RUN_CAP_SECS, TimerMode::Once);
    }
}

/// The men who can have the ball: the fielders and the pitcher.
type Men<'w, 's> =
    Query<'w, 's, &'static Transform, (Or<(With<Fielder>, With<Pitcher>)>, Without<Baseball>)>;

/// How soon the defense can have the ball anywhere, and who has it.
fn read_ball(
    active: &ActivePlay,
    ball: (Vec3, Vec3),
    men: &Men,
    now: f32,
    field: &FieldSpec,
    ruleset: &Ruleset,
) -> LiveBall {
    let pace = &ruleset.pace;
    let (pos, vel) = ball;
    let eta = |from: Vec3, secs: f32| BallEta {
        from,
        secs,
        speed: pace.throw_speed,
    };
    match active.hands() {
        BallHands::Held { man, up_at } => {
            let at = men.get(man).map_or(pos, |tf| tf.translation);
            LiveBall {
                eta: eta(at, (up_at - now).max(0.0) + active.release_secs(pace)),
                held: Some(at),
            }
        }
        BallHands::Thrown { to, arrive_at } => {
            let at = active
                .bag_of(to)
                .map(|b| field.bag(b))
                .or_else(|| men.get(to).ok().map(|tf| tf.translation));
            LiveBall {
                eta: eta(at.unwrap_or(pos), (arrive_at - now).max(0.0)),
                held: None,
            }
        }
        BallHands::Loose { chaser } => {
            let secs = chaser.and_then(|c| men.get(c).ok()).map_or(1.0, |tf| {
                rules::ground_reach_secs(tf.translation, pos, vel, pace)
            });
            // About where he picks it up: it slows as it rolls.
            let there = pos + vel * secs.min(2.0) * 0.6;
            LiveBall {
                eta: eta(there, secs + pace.throw_transfer_secs),
                held: None,
            }
        }
    }
}

/// Runs the live play for a frame, and calls it when it is over.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_the_bases(
    time: Res<Time>,
    mut events: MessageReader<LiveBallEvent>,
    mut play: ResMut<Play>,
    sides: Sides,
    intents: Res<Intents>,
    active: Res<ActivePlay>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    ball_q: Query<(&Transform, &Velocity), With<Baseball>>,
    men: Men,
    mut banner: MessageWriter<PlayBanner>,
) {
    let play = &mut *play;
    let Some(run) = play
        .live
        .run
        .as_mut()
        .filter(|_| play.phase == Phase::InPlay && !play.resolved)
    else {
        events.clear();
        return;
    };
    let mut calls = Vec::new();
    for event in events.read() {
        match *event {
            LiveBallEvent::Caught { .. } => calls.extend(run.catch()),
            LiveBallEvent::Landed { pos } if rules::is_fair(pos, &field) => run.landed(),
            LiveBallEvent::Thrown { wild: true, .. } => run.error = true,
            // A foul ball is `resolve_live_play`'s to call, right after this.
            _ => {}
        }
    }

    let intent = intents.get(sides.score.batting_team());
    let control = sides.running();
    if let Some(control) = control
        && control != RunningControl::Auto
    {
        let call = if intent.secondary {
            RunnerCall::Send
        } else if intent.tactic {
            RunnerCall::Hold
        } else {
            RunnerCall::Neutral
        };
        let toward = rules::aimed_base(intent.aim, &field).map(|b| b + 1);
        if run.order(call, toward) {
            let text = match call {
                RunnerCall::Send => "RUNNER SENT",
                _ => "RUNNER HOLDS",
            };
            banner.write(PlayBanner::new(text, BannerTone::Info));
        }
    }
    let minds = rules::RunnerMinds {
        own_reads: control != Some(RunningControl::Manual),
        batter: match control {
            // (With Manual, the stick only says which runner a button means.)
            Some(RunningControl::Auto | RunningControl::Manual) => RunnerCall::Neutral,
            _ => rules::runner_call_from_aim(intent.aim),
        },
    };

    let Ok((ball_tf, ball_vel)) = ball_q.single() else {
        return;
    };
    let ball = read_ball(
        &active,
        (ball_tf.translation, ball_vel.linvel),
        &men,
        time.elapsed_secs(),
        &field,
        &ruleset,
    );
    calls.extend(run.step(time.delta_secs(), &ball, minds, &field, &ruleset.pace));

    // Each out is called as it happens; the last one is the play's own call.
    if !run.is_over() {
        for call in calls {
            if let LiveCall::Out { station, how } = call {
                let text = match how {
                    rules::LiveOut::Caught => "CAUGHT!".to_string(),
                    _ => format!("OUT AT {}!", rules::base_name(station - 1)),
                };
                banner.write(PlayBanner::new(text, BannerTone::Bad));
            }
        }
    }
}

/// Applies a live play once it is over (or out of time).
pub(super) fn call_live_run(
    mut play: ResMut<Play>,
    ruleset: Res<Ruleset>,
    mut score: ResMut<ScoreBoard>,
    mut bases: ResMut<Bases>,
    mut order: ResMut<BattingOrder>,
    mut banner: MessageWriter<PlayBanner>,
) {
    if play.phase != Phase::InPlay || play.resolved {
        return;
    }
    let Some(result) = play
        .live
        .run
        .as_ref()
        .filter(|run| run.is_over() || play.timer.is_finished())
        .map(rules::LiveRun::result)
    else {
        return;
    };
    let batting = score.batting_team();
    let bunted = play.live.bunted;
    Umpire::new(&mut score, &mut bases, &ruleset, &mut banner).call_live(&result, bunted);
    order.advance(batting);
    play.live.last_outcome = Some(result.as_outcome());
    end_pitch(&mut play, &ruleset.pace, ResultBeat::InPlay);
}
