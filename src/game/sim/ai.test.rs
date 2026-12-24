//! Unit tests for [`super`] — the ai module.

use super::*;
use crate::game::roster::{Bats, Throws};

#[test]
fn draw_target_dt_is_deterministic_and_bounded() {
    // Same seed always draws the same target (the CPU's decision has to
    // be reproducible across frames via `get_or_insert_with`).
    let a = draw_target_dt(12.34, 70.0);
    let b = draw_target_dt(12.34, 70.0);
    assert_eq!(a, b);
    // noise() is in −1.0..1.0, so the draw never exceeds the spread.
    assert!(a.abs() <= 70.0 + f32::EPSILON);

    // A different seed generally draws a different target — spot-check
    // a handful so this isn't a degenerate constant function.
    let distinct = (0..8)
        .map(|i| draw_target_dt(i as f32 * 11.9, 70.0))
        .collect::<Vec<_>>();
    assert!(
        distinct.windows(2).any(|w| (w[0] - w[1]).abs() > 1.0),
        "expected varying draws across seeds, got {distinct:?}"
    );
}

#[test]
fn ready_to_press_fires_on_the_first_frame_dt_reaches_target() {
    // A synthetic dt ramp standing in for `swing_dt_ms` sampled once per
    // frame as a pitch approaches: monotonically increasing, early
    // (negative) to late (positive), like the live ball's timing error.
    let ramp: Vec<f32> = (0..50).map(|i| -100.0 + i as f32 * 4.0).collect();
    let target = 37.0;

    let fired = ramp.iter().position(|&dt| ready_to_press(dt, target));

    // First dt >= 37.0 in the ramp (-100, -96, ..., step 4) is 40.0 at
    // index 35 — pin the exact frame, not just "eventually fires".
    assert_eq!(fired, Some(35));
    assert!(ramp[35] >= target);
    assert!(ramp[34] < target);
}

#[test]
fn ready_to_press_fires_immediately_for_an_already_past_target() {
    // A target earlier than the current dt (the commit landed later
    // than the drawn target) presses on the very same frame — a swing
    // can't be un-pressed to wait for a target already behind it.
    assert!(ready_to_press(-10.0, -50.0));
    assert!(ready_to_press(0.0, 0.0));
}

#[test]
fn ready_to_press_holds_for_a_target_not_yet_reached() {
    assert!(!ready_to_press(-20.0, 10.0));
}

// ── The behind-in-the-count package (TODO 10) ─────────────────────────────

#[test]
fn the_package_arms_engage_together_at_two_balls() {
    // Both sides of the package key on the same count threshold — the
    // pairing is the whole point (a pitcher-only pull converts walks
    // into strikeouts; see the TODO 10 history).
    for balls in 0..=1 {
        assert_eq!(behind_scatter_scale(balls), 1.0);
        assert!(!wants_get_it_over(balls));
        assert_eq!(ahead_timing_scale(balls), 1.0);
        assert_eq!(ahead_chase_scale(balls), 1.0);
    }
    for balls in 2..=3 {
        assert!(behind_scatter_scale(balls) <= 1.0, "balls={balls}");
        assert!(wants_get_it_over(balls), "balls={balls}");
        assert!(ahead_timing_scale(balls) < 1.0, "balls={balls}");
        assert!(ahead_chase_scale(balls) < 1.0, "balls={balls}");
    }
}

#[test]
fn three_ball_counts_take_more_often() {
    // 3-0 is close to an automatic take, 3-1 selective, 3-2 and every
    // other count a normal offer — the walk's whole existence rides on it.
    assert!(count_take_scale(3, 0) < 0.25);
    assert!(count_take_scale(3, 1) < 1.0);
    assert!(count_take_scale(3, 1) > count_take_scale(3, 0));
    assert_eq!(count_take_scale(3, 2), 1.0);
    // The first pitch is taken more often than a mid-count strike, but it
    // is nowhere near the 3-0 take.
    assert!(count_take_scale(0, 0) < 1.0 && count_take_scale(0, 0) > 0.5);
    for balls in 0..=2 {
        for strikes in 0..=2 {
            if (balls, strikes) != (0, 0) {
                assert_eq!(count_take_scale(balls, strikes), 1.0);
            }
        }
    }
}

#[test]
fn ahead_count_timing_draw_is_strictly_tighter() {
    // Same seed, scaled spread: the drawn |target| shrinks by exactly
    // the scale, so the ahead-count hitter's misses are proportionally
    // smaller — whiffs become contact, not the other way around.
    let base = draw_target_dt(12.34, 70.0);
    let ahead = draw_target_dt(12.34, 70.0 * ahead_timing_scale(2));
    assert!(ahead.abs() < base.abs());
    assert_eq!(ahead, base * ahead_timing_scale(2));
}

#[test]
fn steal_rate_is_situational() {
    let mut score = ScoreBoard {
        inning: 3,
        ..Default::default()
    };
    let base = steal_rate(0.05, &score);
    assert!(
        (base - 0.05).abs() < 1e-6,
        "an early, tied game runs at the base rate"
    );
    score.outs = 2;
    assert!(steal_rate(0.05, &score) > base, "two outs: nothing to lose");
    score.outs = 0;
    score.inning = 8;
    assert!(
        steal_rate(0.05, &score) > base,
        "late and close: the running game is on"
    );
    score.home_runs = 6;
    assert_eq!(steal_rate(0.05, &score), 0.0, "nobody runs in a blowout");
}

#[test]
fn a_pitcher_challenges_a_hitter_who_never_offers() {
    // Only deep in the count with two called strikes taken, and only while
    // the hitter has yet to swing — the moment he offers, the honest scatter
    // is back. Taking the way to 3-0 is patience, not passivity.
    for balls in 0..=3 {
        for strikes in 0..=1 {
            assert_eq!(taker_scatter_scale(false, balls, strikes), 1.0);
        }
    }
    assert_eq!(taker_scatter_scale(false, 1, 2), 1.0);
    for balls in 2..=3 {
        assert!(taker_scatter_scale(false, balls, 2) < 1.0, "balls={balls}");
        assert_eq!(taker_scatter_scale(true, balls, 2), 1.0);
    }
}

// ── Count-aware pitch calling ─────────────────────────────────────────────

/// Share of `kind` in a count's call table.
fn share(balls: u32, strikes: u32, kind: PitchKind) -> f32 {
    let mix = pitch_mix(balls, strikes);
    let i = ARSENAL.iter().position(|k| *k == kind).unwrap();
    mix[i] / mix.iter().sum::<f32>()
}

#[test]
fn the_call_follows_the_count() {
    use PitchKind::*;
    // Behind: the heater (MLB throws a fastball 70%+ of the time at 3-0,
    // 3-1 and 2-0, per docs/BASEBALL.md).
    for (b, s) in [(3, 0), (3, 1), (2, 0)] {
        assert!(
            share(b, s, Fastball) + share(b, s, Sinker) >= 0.7,
            "{b}-{s}"
        );
    }
    // Ahead: more breaking balls, fewer heaters.
    for (b, s) in [(0, 2), (1, 2)] {
        let breaking = |b, s| share(b, s, Slider) + share(b, s, Curveball);
        assert!(breaking(b, s) > breaking(0, 0) + 0.1, "{b}-{s}");
        assert!(share(b, s, Fastball) < share(0, 0, Fastball), "{b}-{s}");
    }
    // Every count stays a real mix, never a single pitch.
    for b in 0..=3 {
        for s in 0..=2 {
            assert!(share(b, s, Fastball) < 0.85, "{b}-{s}");
            assert!(share(b, s, Changeup) <= 0.2, "{b}-{s}");
        }
    }
}

#[test]
fn call_pitch_spans_the_table() {
    // A fine sweep of rolls reproduces the weights (and the top of the
    // range never falls off the end of the table).
    for (b, s) in [(0, 0), (3, 0), (0, 2)] {
        let n = 10_000;
        for kind in ARSENAL {
            let hits = (0..n)
                .filter(|i| call_pitch(*i as f32 / n as f32, b, s) == kind)
                .count();
            let got = hits as f32 / n as f32;
            assert!((got - share(b, s, kind)).abs() < 0.002, "{b}-{s} {kind:?}");
        }
        call_pitch(0.999_999, b, s);
    }
}

#[test]
fn the_pitch_called_is_the_pitch_thrown() {
    // Whatever the scatter and the count, the aim decodes back to the
    // called kind — scatter used to turn a third of all pitches into
    // changeups.
    let steps = 12;
    for kind in ARSENAL {
        for ix in -steps..=steps {
            for iy in -steps..=steps {
                let scatter = Vec2::new(ix as f32, iy as f32 * 0.5) * (0.9 / steps as f32);
                for balls in 0..=3 {
                    for chase in [false, true] {
                        for (bats, throws) in [
                            (Bats::Right, Throws::Right),
                            (Bats::Left, Throws::Right),
                            (Bats::Right, Throws::Left),
                            (Bats::Left, Throws::Left),
                        ] {
                            let aim = pitch_aim(kind, scatter, balls, chase, bats, throws);
                            assert_eq!(
                                PitchKind::called(aim, throws),
                                kind,
                                "{scatter} b={balls} {chase} {bats:?} {throws:?}"
                            );
                            assert!(
                                aim.x * bats.mirror() >= -0.45,
                                "never aimed at the batter: {aim} {bats:?} {throws:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn chase_pitches_only_with_the_hitter_in_a_hole() {
    // ...and the hitter in the hole expands his zone to meet them.
    assert!(two_strike_chase_scale(2) > 1.0);
    assert_eq!(two_strike_chase_scale(1), 1.0);
    assert!(chase_rate(0, 2) > chase_rate(1, 2));
    assert!(chase_rate(1, 2) > 0.0);
    for (b, s) in [(0, 0), (0, 1), (2, 2), (3, 2), (3, 0)] {
        assert_eq!(chase_rate(b, s), 0.0, "{b}-{s}");
    }
    // The chase heater sits above where the regular one does.
    let fb = pitch_aim(
        PitchKind::Fastball,
        Vec2::ZERO,
        0,
        false,
        Bats::Right,
        Throws::Right,
    );
    let up = pitch_aim(
        PitchKind::Fastball,
        Vec2::ZERO,
        0,
        true,
        Bats::Right,
        Throws::Right,
    );
    assert!(up.y > fb.y);
}

#[test]
fn a_hitter_who_never_offers_gets_strikes_from_two_balls() {
    // The call goes straight at a statue from two balls — but only one who
    // has stood through two whole plate appearances already; a patient
    // hitter taking to 2-0 keeps the mix.
    assert!(grooves_for_taker(false, 2, 2));
    assert!(!grooves_for_taker(false, 1, 3));
    assert!(!grooves_for_taker(false, 2, 1));
    assert!(!grooves_for_taker(true, 5, 3));
    // The scatter pull waits for two strikes as well.
    assert!(!challenges_taker(false, 2, 1));
    assert!(challenges_taker(false, 2, 2));
}

#[test]
fn the_cpu_launch_aim_thins_the_line_drive_band() {
    // aim.y maps to a base launch of −4° + 36°·(y/2 + ½), so a 10°–25° line
    // drive is aim.y ≈ −0.22..0.61. A uniform aim put ~46% of swings there.
    let n = 2000;
    let aims: Vec<f32> = (0..=n)
        .map(|i| launch_aim_y(-1.0 + 2.0 * i as f32 / n as f32))
        .collect();
    let liners = aims.iter().filter(|y| (-0.22..0.61).contains(*y)).count();
    let share = liners as f32 / aims.len() as f32;
    assert!(share < 0.40, "line-drive share {share}");
    // Choppers at the bottom, and the fly side stops short of the stick top
    // the human keeps for home runs.
    assert!((launch_aim_y(-1.0) + 1.0).abs() < 1e-6);
    let top = aims.iter().copied().fold(f32::MIN, f32::max);
    assert!(top < 0.8 && top > 0.7, "top {top}");
    // Monotone: a higher draw never aims lower.
    assert!(aims.windows(2).all(|w| w[1] >= w[0]));
}

#[test]
fn the_cpu_runner_stretches_to_the_line_and_rarely_past_it() {
    use crate::game::rules::{LEAD_MAX_M, LEAD_NORMAL_M, pickoff_beats_runner, safe_lead_m};
    // The usual target is a lead the runner can still get back from — a
    // real stretch, not a normal lead.
    let usual = stretch_target_m(0.99, 0.4);
    assert!(!pickoff_beats_runner(usual));
    assert!(usual > LEAD_NORMAL_M + 1.0);
    assert!(usual < safe_lead_m());
    // A misread overreaches to the full stretch, and a sharper runner
    // misreads less often.
    assert_eq!(stretch_target_m(0.0, 0.4), LEAD_MAX_M);
    assert!(pickoff_beats_runner(LEAD_MAX_M));
    let misreads = |skill: f32| {
        (0..1000)
            .filter(|i| stretch_target_m(*i as f32 / 1000.0, skill) == LEAD_MAX_M)
            .count()
    };
    assert!(misreads(0.9) < misreads(0.15));
    assert!(misreads(0.15) < 150);
}

#[test]
fn the_pitcher_goes_after_a_lead_past_the_line() {
    use crate::game::rules::{LEAD_MAX_M, LEAD_NORMAL_M};
    for skill in [0.15, 0.4, 0.65, 0.9] {
        let safe = pickoff_throw_rate(LEAD_NORMAL_M + 1.0, skill);
        let caught = pickoff_throw_rate(LEAD_MAX_M, skill);
        assert!(caught > 4.0 * safe, "skill {skill}: {safe} vs {caught}");
        assert!(safe < 0.1);
    }
}

// ── Manager's calls ───────────────────────────────────────────────────────

fn late(inning: u32, top: bool, home: u32, away: u32) -> ScoreBoard {
    ScoreBoard {
        inning,
        top_of_inning: top,
        home_runs: home,
        away_runs: away,
        ..Default::default()
    }
}

fn tweak(mut score: ScoreBoard, f: impl FnOnce(&mut ScoreBoard)) -> ScoreBoard {
    f(&mut score);
    score
}

fn on(occupied: &[usize]) -> Bases {
    let mut bases = Bases::new(3);
    for &b in occupied {
        bases.set(b, true);
    }
    bases
}

#[test]
fn the_cpu_bunts_only_in_a_late_close_sacrifice_spot() {
    // Top of the 8th, away (batting) down one, runner on first, nobody out.
    let spot = late(8, true, 3, 2);
    assert!(sac_bunt_spot(&spot, &on(&[0]), 9));
    assert!(sac_bunt_spot(&spot, &on(&[1]), 9));
    // Not early, not with an out, not with third occupied, not up a run,
    // not with two strikes, never in a one-inning game.
    assert!(!sac_bunt_spot(&late(3, true, 3, 2), &on(&[0]), 9));
    assert!(!sac_bunt_spot(
        &tweak(late(8, true, 3, 2), |s| s.outs = 1),
        &on(&[0]),
        9
    ));
    assert!(!sac_bunt_spot(&spot, &on(&[0, 2]), 9));
    assert!(!sac_bunt_spot(&late(8, true, 2, 3), &on(&[0]), 9));
    assert!(!sac_bunt_spot(
        &tweak(late(8, true, 3, 2), |s| s.strikes = 2),
        &on(&[0]),
        9
    ));
    assert!(!sac_bunt_spot(&late(1, true, 0, 0), &on(&[0]), 1));
}

#[test]
fn the_cpu_walks_a_batter_only_with_first_open_and_a_runner_in_scoring_position() {
    let spot = tweak(late(9, false, 4, 4), |s| s.outs = 1);
    assert!(intentional_walk_spot(&spot, &on(&[1]), 9));
    assert!(intentional_walk_spot(&spot, &on(&[1, 2]), 9));
    assert!(
        !intentional_walk_spot(&spot, &on(&[0, 1]), 9),
        "first occupied"
    );
    assert!(!intentional_walk_spot(&spot, &on(&[]), 9), "nobody to stop");
    assert!(
        !intentional_walk_spot(&late(9, false, 4, 4), &on(&[1]), 9),
        "nobody out"
    );
    let ahead_in_count = tweak(late(9, false, 4, 4), |s| {
        s.outs = 1;
        s.balls = 1;
    });
    assert!(!intentional_walk_spot(&ahead_in_count, &on(&[1]), 9));
    let blowout = tweak(late(9, false, 2, 4), |s| s.outs = 1);
    assert!(!intentional_walk_spot(&blowout, &on(&[1]), 9), "a blowout");
}

#[test]
fn the_other_arm_pitches_the_mirror_image() {
    // A pitcher of the other arm against the mirrored batter throws the
    // authored pitcher's exact mirror image: same economy, other side.
    let other = match rules::AUTHORED_ARM {
        Throws::Left => Throws::Right,
        Throws::Right => Throws::Left,
    };
    for kind in ARSENAL {
        for balls in 0..=3 {
            for chase in [false, true] {
                let scatter = Vec2::new(0.3, -0.2);
                let a = pitch_aim(
                    kind,
                    scatter,
                    balls,
                    chase,
                    Bats::Right,
                    rules::AUTHORED_ARM,
                );
                let b = pitch_aim(kind, Vec2::new(-0.3, -0.2), balls, chase, Bats::Left, other);
                assert!(
                    (a.x + b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5,
                    "{kind:?}: {a} vs {b}"
                );
            }
        }
    }
}
