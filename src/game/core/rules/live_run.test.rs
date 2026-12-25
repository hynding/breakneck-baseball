//! Unit tests for [`super`] — live runners, forces, tags and rundowns.

use super::*;
use crate::game::variant::{Ruleset, VariantId};

const DT: f32 = 1.0 / 60.0;
const READS: RunnerMinds = RunnerMinds {
    own_reads: true,
    batter: RunnerCall::Neutral,
};
const TOLD: RunnerMinds = RunnerMinds {
    own_reads: false,
    batter: RunnerCall::Neutral,
};

struct Park {
    field: FieldSpec,
    rules: Ruleset,
}

fn park() -> Park {
    Park {
        field: VariantId::Standard.field(),
        rules: VariantId::Standard.rules(),
    }
}

fn on(bags: &[usize]) -> Bases {
    let mut bases = Bases::new(3);
    for &b in bags {
        bases.set(b, true);
    }
    bases
}

impl Park {
    fn run(&self, bags: &[usize], outs: u32, class: ContactClass) -> LiveRun {
        LiveRun::new(
            &on(bags),
            outs,
            3,
            false,
            class,
            None,
            &self.field,
            &self.rules.pace,
        )
    }

    fn step(&self, run: &mut LiveRun, ball: &LiveBall, minds: RunnerMinds) -> Vec<LiveCall> {
        run.step(DT, ball, minds, &self.field, &self.rules.pace)
    }

    /// Steps until the play is over or `secs` are up.
    fn play(&self, run: &mut LiveRun, ball: LiveBall, minds: RunnerMinds, secs: f32) {
        let mut t = 0.0;
        while t < secs && !run.is_over() {
            self.step(run, &ball, minds);
            t += DT;
        }
    }

    fn held(&self, at: Vec3) -> LiveBall {
        LiveBall {
            eta: BallEta {
                from: at,
                secs: 0.0,
                speed: 27.0,
            },
            held: Some(at),
        }
    }
}

/// Nobody will have it for `secs`, and then only out at the fence.
fn loose(secs: f32) -> LiveBall {
    LiveBall {
        eta: BallEta {
            from: Vec3::new(0.0, 0.0, 100.0),
            secs,
            speed: 27.0,
        },
        held: None,
    }
}

#[test]
fn a_ball_to_nobody_scores_a_run_and_moves_the_batter() {
    let p = park();
    let mut run = p.run(&[2], 0, ContactClass::Grounder);
    run.landed();
    p.play(&mut run, loose(1.5), READS, 6.0);
    let result = run.result();
    assert_eq!((result.runs, result.outs), (1, 0));
    assert!(result.batter >= 1, "{result:?}");
}

#[test]
fn the_ball_at_the_bag_first_forces_the_batter_out() {
    let p = park();
    let mut run = p.run(&[], 0, ContactClass::Grounder);
    run.landed();
    let calls = p.step(&mut run, &p.held(p.field.bag(0)), READS);
    assert_eq!(
        calls,
        [LiveCall::Out {
            station: 1,
            how: LiveOut::Force
        }]
    );
    assert!(run.is_over());
    assert_eq!(run.result().as_outcome(), Outcome::Out(OutKind::Ground));
}

#[test]
fn getting_the_batter_first_takes_the_force_off_second() {
    let p = park();
    let mut run = p.run(&[0], 0, ContactClass::Grounder);
    run.landed();
    assert!(run.is_forced(0));
    p.step(&mut run, &p.held(p.field.bag(0)), READS);
    assert!(!run.is_forced(0), "he may stay or go now");
    // So the ball on second base alone gets nobody.
    let calls = p.step(&mut run, &p.held(p.field.bag(1)), READS);
    assert_eq!(calls, []);
}

#[test]
fn second_then_first_is_a_double_play() {
    let p = park();
    let mut run = p.run(&[0], 0, ContactClass::Grounder);
    run.landed();
    p.step(&mut run, &p.held(p.field.bag(1)), READS);
    p.step(&mut run, &p.held(p.field.bag(0)), READS);
    let result = run.result();
    assert_eq!(result.outs, 2);
    assert_eq!(result.as_outcome(), Outcome::DoublePlay { out_base: 1 });
}

#[test]
fn a_runner_between_bags_is_tagged_and_one_on_a_bag_is_not() {
    let p = park();
    let mut run = p.run(&[1], 0, ContactClass::Grounder);
    run.landed();
    run.runners[0].at = 2.5;
    run.runners[0].goal = 3;
    let here = path_pos(2.5, &p.field);
    let calls = p.step(&mut run, &p.held(here), TOLD);
    assert!(matches!(
        calls[..],
        [LiveCall::Out {
            how: LiveOut::Tag,
            ..
        }]
    ));

    let mut run = p.run(&[1], 0, ContactClass::Grounder);
    run.landed();
    run.runners[0].at = 2.0;
    let calls = p.step(&mut run, &p.held(p.field.bag(1)), TOLD);
    assert_eq!(calls, []);
}

#[test]
fn a_caught_ball_sends_them_back_and_the_bag_doubles_them_off() {
    let p = park();
    let mut run = p.run(&[0], 0, ContactClass::CatchableFly);
    p.play(&mut run, loose(3.0), READS, 2.0);
    assert!(run.runners[0].at > 1.4, "he reads it halfway");
    let calls = run.catch();
    assert_eq!(calls.len(), 1);
    let calls = p.step(&mut run, &p.held(p.field.bag(0)), READS);
    assert!(matches!(
        calls[..],
        [LiveCall::Out {
            station: 1,
            how: LiveOut::DoubledOff
        }]
    ));
    assert_eq!(run.result().outs, 2);
}

#[test]
fn a_bag_touched_before_the_catch_doesnt_count() {
    // Two out in a four-out half, so he ran on contact and is past second
    // when it is caught.
    let p = park();
    let mut run = p.run(&[0], 2, ContactClass::CatchableFly);
    run.outs_per_half = 4;
    p.play(&mut run, loose(9.0), READS, 5.0);
    assert_eq!(run.runners[0].touched, 2);
    run.catch();
    p.play(&mut run, loose(1.0), READS, 6.0);
    assert_eq!(run.result().bases.iter().position(|b| b.is_some()), Some(0));
}

#[test]
fn he_tags_up_on_a_deep_fly_only_if_he_beats_the_throw() {
    let p = park();
    for (depth, scores) in [(110.0, true), (35.0, false)] {
        let mut run = p.run(&[2], 0, ContactClass::DeepFly);
        p.play(&mut run, loose(4.0), READS, 3.0);
        run.catch();
        let deep = Vec3::new(0.0, 0.0, depth);
        p.play(&mut run, p.held(deep), READS, 8.0);
        assert_eq!(run.result().runs, u32::from(scores), "from {depth} m");
        assert!(run.is_over());
    }
}

#[test]
fn a_manual_runner_waits_to_be_sent() {
    let p = park();
    let mut run = p.run(&[1], 0, ContactClass::Grounder);
    run.landed();
    p.play(&mut run, loose(9.0), TOLD, 6.0);
    assert_eq!(run.runners[0].touched, 2, "nobody sent him");
    assert_eq!(run.runners[1].touched, 1, "the batter still runs it out");
    assert!(run.order(RunnerCall::Send, None));
    p.play(&mut run, loose(9.0), TOLD, 6.0);
    assert_eq!(run.runners[0].touched, 3);
    assert_eq!(run.runners[0].fate, Fate::Running, "one bag at a time");
}

#[test]
fn a_loose_ball_nobody_wants_ends_the_play() {
    let p = park();
    let mut run = p.run(&[], 0, ContactClass::Grounder);
    run.landed();
    p.play(&mut run, loose(1.0), TOLD, 20.0);
    assert!(run.is_over());
    assert_eq!(run.result().batter, 1);
}

#[test]
fn the_stick_picks_the_runner_and_pushes_the_one_ahead() {
    let p = park();
    let mut run = p.run(&[0, 1], 0, ContactClass::Grounder);
    run.landed();
    p.play(&mut run, loose(9.0), TOLD, 6.0);
    // They stand on third, second and first; sending the man on second to
    // third moves the one already there.
    assert!(run.order(RunnerCall::Send, Some(3)));
    assert_eq!(run.runners[1].goal, 3);
    assert_eq!(run.runners[0].goal, 4);
}

#[test]
fn called_back_he_goes_back() {
    let p = park();
    let mut run = p.run(&[1], 0, ContactClass::Grounder);
    run.landed();
    run.order(RunnerCall::Send, Some(3));
    p.play(&mut run, loose(9.0), TOLD, 1.0);
    assert!(run.runners[0].at > 2.2);
    assert!(run.order(RunnerCall::Hold, Some(3)));
    p.play(&mut run, loose(9.0), TOLD, 4.0);
    assert_eq!(run.runners[0].at, 2.0);
}

#[test]
fn nobody_goes_back_to_a_bag_the_man_behind_has() {
    let p = park();
    let mut run = p.run(&[0], 0, ContactClass::Grounder);
    run.landed();
    for _ in 0..1200 {
        p.step(&mut run, &loose(2.0), READS);
        let on: Vec<f32> = run
            .runners
            .iter()
            .filter(|r| r.fate == Fate::Running)
            .map(|r| r.at)
            .collect();
        assert!(on.windows(2).all(|w| w[0] > w[1]), "{on:?}");
    }
}

#[test]
fn no_run_counts_when_the_third_out_is_a_force() {
    let p = park();
    let mut run = p.run(&[0, 2], 2, ContactClass::Grounder);
    run.landed();
    run.runners[0].at = 3.999;
    p.step(&mut run, &loose(9.0), READS);
    assert_eq!(run.result().runs, 1, "he is in");
    p.step(&mut run, &p.held(p.field.bag(1)), READS);
    assert!(run.is_over());
    assert_eq!(run.result().runs, 0, "and it doesn't count");
}

#[test]
fn a_run_ahead_of_a_third_out_tag_counts() {
    let p = park();
    let mut run = p.run(&[1, 2], 2, ContactClass::Grounder);
    run.landed();
    run.runners[0].at = 3.999;
    run.runners[1].at = 2.5;
    run.runners[1].goal = 3;
    p.step(&mut run, &loose(9.0), TOLD);
    let here = path_pos(run.runners[1].at, &p.field);
    p.step(&mut run, &p.held(here), TOLD);
    let result = run.result();
    assert_eq!((result.runs, result.outs), (1, 1));
}

#[test]
fn a_rundown_ends() {
    for start in [2.3, 2.5, 2.7] {
        for has in [0, 1] {
            run_him_down(start, has);
        }
    }
}

fn run_him_down(start: f32, mut has: usize) {
    // Caught between second and third with the ball in the middle of the
    // infield: the defense plays itself, and he is out or safe on a bag in
    // well under the time a play is allowed.
    let p = park();
    let pace = &p.rules.pace;
    let mut run = p.run(&[1], 0, ContactClass::Grounder);
    run.landed();
    run.runners[1].fate = Fate::Out;
    run.runners[0].at = start;
    run.runners[0].goal = 3;
    // The men on second and third, and which of them has the ball.
    let mut men = [p.field.bag(1), p.field.bag(2)];
    let mut flight = 0.0_f32;
    let mut throws = 0;
    let mut secs = 0.0;
    while !run.is_over() && secs < 25.0 {
        secs += DT;
        let holding = flight <= 0.0;
        let ball = LiveBall {
            eta: BallEta {
                from: men[has],
                secs: if holding {
                    pace.relay_transfer_secs
                } else {
                    flight
                },
                speed: pace.throw_speed,
            },
            held: holding.then_some(men[has]),
        };
        p.step(&mut run, &ball, READS);
        flight -= DT;
        let mut to = [p.field.bag(1), p.field.bag(2)];
        if holding {
            let play = run.defense_play(
                &BallEta {
                    from: men[has],
                    secs: pace.relay_transfer_secs,
                    speed: pace.throw_speed,
                },
                pace.fielder_speed,
                |b| match b {
                    1 | 2 => {
                        let man = b - 1;
                        if man == has {
                            f32::INFINITY
                        } else {
                            flat(men[man], p.field.bag(b)) / pace.fielder_speed
                        }
                    }
                    _ => f32::INFINITY,
                },
                &p.field,
                pace,
            );
            match play {
                DefensePlay::RunTo(there) => to[has] = there,
                DefensePlay::Throw(b) => {
                    flight = pace.relay_transfer_secs
                        + flat(men[has], p.field.bag(b)) / pace.throw_speed;
                    has = b - 1;
                    throws += 1;
                }
                DefensePlay::Hold => {}
            }
        }
        for (man, goal) in men.iter_mut().zip(to) {
            let way = goal - *man;
            *man += way.clamp_length_max(pace.fielder_speed * DT);
        }
    }
    assert!(
        run.is_over(),
        "still going after {secs} s and {throws} throws"
    );
    assert!(
        secs < 12.0,
        "from {start}, {has}: {secs} s, {throws} throws"
    );
    assert!(throws <= 5, "from {start}, {has}: {throws} throws");
}

#[test]
fn the_result_goes_on_the_board() {
    let p = park();
    let mut score = ScoreBoard {
        strikes: 2,
        ..Default::default()
    };
    let mut bases = on(&[0, 2]);
    let result = LiveResult {
        outs: 1,
        runs: 1,
        bases: vec![Some(bases.batter()), None, None],
        batter: 1,
        batter_out: None,
        runner_out: Some((2, LiveOut::Force)),
        error: false,
    };
    apply_live(&mut score, &mut bases, &p.rules, &result);
    assert_eq!(score.away_runs + score.home_runs, 1);
    assert_eq!((score.outs, score.strikes), (1, 0));
    assert!(bases.is_occupied(0) && !bases.is_occupied(1) && !bases.is_occupied(2));
}
