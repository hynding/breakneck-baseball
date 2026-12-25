//! Unit tests for [`super`] — the resolve module.

use super::super::best_catcher;
use super::super::test_support::*;
use super::*;
use crate::game::rules::Runner;
use crate::game::variant::VariantId;

#[test]
fn force_chain_extends_from_home() {
    // Batter on first is always forced; the chain reaches only as far as
    // the runners are contiguous from first.
    assert!(is_forced(&with(&[0]), 0));
    assert!(is_forced(&with(&[0, 1]), 1));
    assert!(!is_forced(&with(&[1]), 1)); // gap at first: runner on second free
    assert!(!is_forced(&with(&[0, 2]), 2)); // gap at second: runner on third free
    assert!(is_forced(&loaded(), 2)); // bases loaded: everyone forced
}

// ── Live-play races ───────────────────────────────────────────────────────

#[test]
fn routine_fly_gets_run_down() {
    // A can-of-corn to shallow centre hangs ~3 s; the middle infield
    // reaches it with time to spare.
    let f = std_field();
    assert!(
        best_catcher(
            &f.fielder_positions,
            Vec3::new(0.0, 0.0, 44.0),
            3.0,
            &PaceTuning::default()
        )
        .is_some()
    );
}

#[test]
fn sinking_liner_falls_in() {
    // A liner dying at 55 m hangs ~1.5 s: nobody can get there.
    let f = std_field();
    assert!(
        best_catcher(
            &f.fielder_positions,
            Vec3::new(0.0, 0.0, 55.0),
            1.5,
            &PaceTuning::default()
        )
        .is_none()
    );
}

#[test]
fn catches_map_to_pop_fly_and_foul_pop() {
    let f = std_field();
    let r = std_rules();
    let catch = |pos: Vec3| resolve_catch(pos, &empty(), 0, false, RunnerCall::Neutral, &f, &r);
    assert_eq!(catch(Vec3::new(0.0, 0.0, 12.0)), OutKind::Pop);
    assert_eq!(
        catch(Vec3::new(0.0, 0.0, 50.0)),
        OutKind::Fly {
            deep: false,
            tag: TagUp::Hold
        }
    );
    assert_eq!(
        catch(Vec3::new(0.0, 0.0, 80.0)),
        OutKind::Fly {
            deep: true,
            tag: TagUp::Hold
        }
    );
    assert_eq!(catch(Vec3::new(-30.0, 0.0, 10.0)), OutKind::FoulPop);
}

#[test]
fn quick_infield_gather_beats_the_batter() {
    assert_eq!(
        resolve_gathered(
            Vec3::new(0.0, 0.0, 7.0),
            1.2,
            &Bases::default(),
            &std_field(),
            &std_rules()
        ),
        Outcome::Out(OutKind::Ground)
    );
}

#[test]
fn slow_infield_gather_is_an_infield_single() {
    assert_eq!(
        resolve_gathered(
            Vec3::new(0.0, 0.0, 26.0),
            3.0,
            &Bases::default(),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(1)
    );
}

#[test]
fn shallow_outfield_gather_concedes_a_single() {
    assert_eq!(
        resolve_gathered(
            Vec3::new(0.0, 0.0, 35.0),
            2.6,
            &Bases::default(),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(1)
    );
}

#[test]
fn deep_gap_gather_is_a_double() {
    assert_eq!(
        resolve_gathered(
            Vec3::new(50.0, 0.0, 95.0),
            5.8,
            &Bases::default(),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(2)
    );
}

#[test]
fn ball_to_the_wall_is_a_triple() {
    assert_eq!(
        resolve_gathered(
            Vec3::new(0.0, 0.0, 120.0),
            7.5,
            &Bases::default(),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(3)
    );
}

// ── Throw-target selection ────────────────────────────────────────────────

#[test]
fn bases_empty_throws_to_first() {
    assert_eq!(
        throw_target(
            Vec3::new(0.0, 0.0, 7.0),
            1.2,
            0.0,
            &empty(),
            false,
            0,
            &std_field(),
            &pace()
        ),
        0
    );
}

#[test]
fn runner_on_first_takes_the_force_at_second() {
    // Gathered near second with a runner on first: the lead force is on
    // and the short throw beats the runner.
    assert_eq!(
        throw_target(
            Vec3::new(0.0, 0.0, 30.0),
            1.2,
            0.0,
            &with(&[0]),
            false,
            0,
            &std_field(),
            &pace()
        ),
        1
    );
}

#[test]
fn runner_on_second_is_not_forced() {
    // No runner on first, so second base is not a force — take first.
    assert_eq!(
        throw_target(
            Vec3::new(0.0, 0.0, 30.0),
            1.2,
            0.0,
            &with(&[1]),
            false,
            0,
            &std_field(),
            &pace()
        ),
        0
    );
}

#[test]
fn bases_loaded_forces_the_play_at_home() {
    let field = std_field();
    assert_eq!(
        throw_target(
            Vec3::new(-5.0, 0.0, 10.0),
            0.8,
            0.0,
            &loaded(),
            false,
            0,
            &field,
            &pace()
        ),
        field.base_count()
    );
}

#[test]
fn late_gather_falls_back_to_first() {
    // Gathered so late that no throw beats any runner: still play to
    // first — the conventional, "most reasonable" attempt.
    assert_eq!(
        throw_target(
            Vec3::new(0.0, 0.0, 60.0),
            6.0,
            0.0,
            &with(&[0]),
            false,
            0,
            &std_field(),
            &pace()
        ),
        0
    );
}

#[test]
fn outfield_double_draws_the_throw_to_second() {
    // A clean gap double: no force is winnable, so the throw goes ahead
    // of the batter to the bag he's stretching for.
    assert_eq!(
        throw_target(
            Vec3::new(0.0, 0.0, 110.0),
            6.5,
            0.0,
            &empty(),
            false,
            0,
            &std_field(),
            &pace()
        ),
        1
    );
}

#[test]
fn hit_and_run_jump_takes_the_force_off_the_table() {
    // A mid-infield gather that forces the standing-start runner at
    // second — but with the windup jump the throw can't win there, so
    // the smart throw goes to first instead.
    let pos = Vec3::new(0.0, 0.0, 20.0);
    assert_eq!(
        throw_target(pos, 1.2, 0.0, &with(&[0]), false, 0, &std_field(), &pace()),
        1
    );
    assert_eq!(
        throw_target(pos, 1.2, 0.0, &with(&[0]), true, 0, &std_field(), &pace()),
        0
    );
}

// ── Thrown-ball resolution ────────────────────────────────────────────────

fn neutral(pos: Vec3, t: f32, target: usize, bases: &Bases, f: &FieldSpec, r: &Ruleset) -> Outcome {
    resolve_thrown(
        pos,
        t,
        0.0,
        target,
        bases,
        false,
        0,
        RunnerCall::Neutral,
        f,
        r,
    )
}

#[test]
fn prompt_throw_to_first_matches_resolve_gathered() {
    let (f, r) = (std_field(), std_rules());
    for (pos, t) in [
        (Vec3::new(0.0, 0.0, 7.0), 1.2),
        (Vec3::new(0.0, 0.0, 26.0), 3.0),
        (Vec3::new(0.0, 0.0, 35.0), 2.6),
        (Vec3::new(50.0, 0.0, 95.0), 5.8),
    ] {
        assert_eq!(
            neutral(pos, t, 0, &empty(), &f, &r),
            resolve_gathered(pos, t, &Bases::default(), &f, &r),
            "at {pos:?} t={t}"
        );
    }
}

#[test]
fn quick_force_at_second_turns_two() {
    // Sharp play near the bag: the force arrives early and the relay to
    // first still beats the batter — the classic double play.
    assert_eq!(
        neutral(
            Vec3::new(0.0, 0.0, 28.0),
            1.2,
            1,
            &with(&[0]),
            &std_field(),
            &std_rules()
        ),
        Outcome::DoublePlay { out_base: 1 }
    );
}

#[test]
fn slow_force_at_second_is_a_fielders_choice() {
    // A weak roller near the plate: the force barely beats the runner,
    // and the long relay cannot double the batter.
    assert_eq!(
        neutral(
            Vec3::new(0.0, 0.0, 5.0),
            1.8,
            1,
            &with(&[0]),
            &std_field(),
            &std_rules()
        ),
        Outcome::FieldersChoice { out_base: 1 }
    );
}

#[test]
fn throw_behind_the_play_concedes_the_single() {
    // Third base is not a force with only a runner on first: the throw
    // there gets nobody, and the batter has the single.
    assert_eq!(
        neutral(
            Vec3::new(0.0, 0.0, 28.0),
            1.2,
            2,
            &with(&[0]),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(1)
    );
}

#[test]
fn bases_loaded_quick_throw_home_turns_two() {
    // The 2-3 special: force at the plate, relay to first in time.
    let field = std_field();
    assert_eq!(
        neutral(
            Vec3::new(-5.0, 0.0, 10.0),
            0.8,
            field.base_count(),
            &loaded(),
            &field,
            &std_rules()
        ),
        Outcome::DoublePlay {
            out_base: field.base_count()
        }
    );
}

#[test]
fn outfield_gather_cannot_force_anyone() {
    // Even aimed at a live force, a deep gather concedes: the out at any
    // bag is only contested from infield range.
    assert_eq!(
        neutral(
            Vec3::new(0.0, 0.0, 60.0),
            3.5,
            1,
            &with(&[0]),
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(1)
    );
}

#[test]
fn hit_and_run_beats_the_force_at_second() {
    // The jump the runner got at the windup makes the force unwinnable;
    // the play falls through to a plain single.
    assert_eq!(
        resolve_thrown(
            Vec3::new(0.0, 0.0, 28.0),
            1.2,
            0.0,
            1,
            &with(&[0]),
            true,
            0,
            RunnerCall::Neutral,
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(1)
    );
}

#[test]
fn sent_batter_is_cut_down_stretching() {
    // A shallow-outfield single with the batter sent: the extra base is
    // not there, and the batter is out on the bases with the single's
    // advancement preserved for the other runners.
    assert_eq!(
        resolve_thrown(
            Vec3::new(0.0, 0.0, 60.0),
            3.5,
            0.0,
            0,
            &empty(),
            false,
            0,
            RunnerCall::Send,
            &std_field(),
            &std_rules()
        ),
        Outcome::Out(OutKind::Stretching { advanced: 1 })
    );
}

#[test]
fn sent_batter_stretches_a_double_into_a_triple() {
    // Deep in the gap the softer stretch race is winnable.
    assert_eq!(
        resolve_thrown(
            Vec3::new(0.0, 0.0, 110.0),
            6.5,
            0.0,
            0,
            &empty(),
            false,
            0,
            RunnerCall::Send,
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit(3)
    );
}

#[test]
fn held_batter_banks_the_single() {
    // The same deep ball played safe stops a base short of the walk.
    let neutral_bases = match resolve_thrown(
        Vec3::new(0.0, 0.0, 110.0),
        6.5,
        0.0,
        0,
        &empty(),
        false,
        0,
        RunnerCall::Neutral,
        &std_field(),
        &std_rules(),
    ) {
        Outcome::Hit(n) => n,
        other => panic!("expected a hit, got {other:?}"),
    };
    assert_eq!(
        resolve_thrown(
            Vec3::new(0.0, 0.0, 110.0),
            6.5,
            0.0,
            0,
            &empty(),
            false,
            0,
            RunnerCall::Hold,
            &std_field(),
            &std_rules()
        ),
        Outcome::Hit((neutral_bases - 1).max(1))
    );
}

// ── Runner reads: the extra base and the tag from third ────────────────────

#[test]
fn tag_from_third_races_the_throw_home() {
    // Straightaway catches with a runner on third and nobody out: deep
    // enough scores, a medium fly is a gamble the throw wins, a shallow
    // one holds. Two out, the catch ends the inning — nobody tags.
    let (f, r) = (std_field(), std_rules());
    let at = |z: f32| Vec3::new(0.0, 0.0, z);
    assert_eq!(read_tag_up(at(80.0), &with(&[2]), 0, &f, &r), TagUp::Scores);
    assert_eq!(
        read_tag_up(at(63.0), &with(&[2]), 1, &f, &r),
        TagUp::ThrownOut
    );
    assert_eq!(read_tag_up(at(50.0), &with(&[2]), 0, &f, &r), TagUp::Hold);
    assert_eq!(read_tag_up(at(80.0), &with(&[2]), 2, &f, &r), TagUp::Hold);
    assert_eq!(read_tag_up(at(80.0), &with(&[1]), 0, &f, &r), TagUp::Hold);
    // The hit-and-run runner is doubled off instead.
    assert_eq!(
        resolve_catch(at(80.0), &with(&[2]), 0, true, RunnerCall::Neutral, &f, &r),
        OutKind::Fly {
            deep: true,
            tag: TagUp::Hold
        }
    );
}

#[test]
fn runner_on_second_reads_a_single_for_home() {
    // A single gathered in shallow centre, one out: a quick gather holds
    // him at third, a slower one sends him into a throw that gets him, a
    // slower one still scores him.
    let (f, p) = (std_field(), pace());
    let pos = Vec3::new(0.0, 0.0, 60.0);
    let read = |t: f32| read_extra_base(pos, t, 0.0, &with(&[1]), 1, 1, false, &f, &p).unwrap();
    assert!(!read(3.0).go);
    let close = read(3.5);
    assert_eq!((close.from, close.to), (1, f.base_count()));
    assert!(close.go && !close.beats_throw && close.contested);
    assert!(read(4.0).go && read(4.0).beats_throw);
    // Nobody to read: the runner from third scores on the single anyway.
    assert!(read_extra_base(pos, 4.0, 0.0, &with(&[2]), 1, 1, false, &f, &p).is_none());
    // The hit-and-run jump already bought the extra base.
    assert!(read_extra_base(pos, 4.0, 0.0, &with(&[1]), 1, 1, true, &f, &p).is_none());
}

#[test]
fn a_ball_in_the_air_holds_the_runner_halfway_until_it_drops() {
    // Runner on first, one out, a single gathered in right-centre: off a
    // grounder through the hole he reads third; off a fly that dropped in
    // late he was holding halfway and stops at second. With two out he
    // ran on contact either way.
    let (f, p) = (std_field(), pace());
    let pos = Vec3::new(-20.0, 0.0, 70.0);
    let read = |landed: f32, outs| {
        read_extra_base(pos, 4.2, landed, &with(&[0]), 1, outs, false, &f, &p).unwrap()
    };
    assert_eq!(read(0.3, 1).to, 2);
    assert!(read(0.3, 1).go);
    assert!(!read(3.0, 1).go);
    assert!(read(3.0, 2).go);
    // A quick liner that is down before he would have reached halfway
    // anyway costs him nothing.
    assert_eq!(read(1.0, 1), read(0.3, 1));
}

#[test]
fn two_outs_send_the_runner_on_contact() {
    // The same gather that holds him with one out sends him with two.
    let (f, p) = (std_field(), pace());
    let pos = Vec3::new(0.0, 0.0, 60.0);
    let read = |outs| read_extra_base(pos, 3.2, 0.0, &with(&[1]), 1, outs, false, &f, &p).unwrap();
    assert!(!read(1).go);
    assert!(read(2).go);
}

#[test]
fn close_play_at_the_plate_draws_the_throw_home() {
    let (f, r) = (std_field(), std_rules());
    let home = f.base_count();
    let pos = Vec3::new(0.0, 0.0, 60.0);
    let bases = with(&[1]);
    // Contestable: the throw goes home and cuts him down.
    assert_eq!(
        throw_target(pos, 3.5, 0.0, &bases, false, 1, &f, &r.pace),
        home
    );
    assert_eq!(
        neutral_outs(pos, 3.5, home, &bases, 1, &f, &r),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: false
        }
    );
    // He beats it: still a play at the plate, and he's safe.
    assert_eq!(
        throw_target(pos, 4.0, 0.0, &bases, false, 1, &f, &r.pace),
        home
    );
    assert_eq!(
        neutral_outs(pos, 4.0, home, &bases, 1, &f, &r),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: true
        }
    );
    // Hopelessly late: the throw goes ahead of the batter, conceding the run.
    assert_eq!(
        throw_target(pos, 5.5, 0.0, &bases, false, 1, &f, &r.pace),
        0
    );
    assert_eq!(
        neutral_outs(pos, 5.5, 0, &bases, 1, &f, &r),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: true
        }
    );
    // A quick gather holds him at third: a plain single.
    assert_eq!(
        neutral_outs(pos, 3.0, 0, &bases, 1, &f, &r),
        Outcome::Hit(1)
    );
}

#[test]
fn throw_elsewhere_concedes_the_extra_base() {
    // A human defense throwing to second while the runner goes home from
    // second: nobody covers the plate race, he scores.
    let (f, r) = (std_field(), std_rules());
    let pos = Vec3::new(0.0, 0.0, 60.0);
    assert_eq!(
        neutral_outs(pos, 3.5, 1, &with(&[1]), 1, &f, &r),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: true
        }
    );
}

#[test]
fn lead_runner_orders_override_his_read() {
    // Runner on second, one out, single to shallow centre gathered at 3.0 s:
    // on his own he holds at third. Sent, he goes home — out if the throw
    // comes home, safe if it goes elsewhere. Held on the 4.0 s gather he
    // would have scored on, he stops at third.
    let (f, r) = (std_field(), std_rules());
    let home = f.base_count();
    let pos = Vec3::new(0.0, 0.0, 60.0);
    let bases = with(&[1]);
    let thrown = |t: f32, target: usize, lead: RunnerCall| {
        let orders = RunnerOrders {
            batter: RunnerCall::Neutral,
            lead,
        };
        resolve_thrown(pos, t, 0.0, target, &bases, false, 1, orders, &f, &r)
    };
    assert_eq!(thrown(3.0, 0, RunnerCall::Neutral), Outcome::Hit(1));
    assert_eq!(
        thrown(3.0, home, RunnerCall::Send),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: false
        }
    );
    assert_eq!(
        thrown(3.0, 0, RunnerCall::Send),
        Outcome::ExtraBase {
            hit: 1,
            runner: 1,
            safe: true
        }
    );
    assert_eq!(thrown(4.0, home, RunnerCall::Hold), Outcome::Hit(1));
    // A bare batter's call leaves the lead runner to his read.
    assert_eq!(
        resolve_thrown(
            pos,
            3.0,
            0.0,
            0,
            &bases,
            false,
            1,
            RunnerCall::Neutral,
            &f,
            &r
        ),
        thrown(3.0, 0, RunnerCall::Neutral)
    );
}

#[test]
fn tag_up_orders_send_or_hold_the_runner_on_third() {
    let (f, r) = (std_field(), std_rules());
    let at = |z: f32| Vec3::new(0.0, 0.0, z);
    let on_third = with(&[2]);
    // Neutral is his own read.
    for z in [50.0, 63.0, 80.0] {
        assert_eq!(
            tag_up_with(RunnerCall::Neutral, at(z), &on_third, 0, &f, &r),
            read_tag_up(at(z), &on_third, 0, &f, &r)
        );
    }
    // Held, he never goes, even on the deep fly he would score on.
    assert_eq!(
        tag_up_with(RunnerCall::Hold, at(80.0), &on_third, 0, &f, &r),
        TagUp::Hold
    );
    // Sent on a shallow fly his read passes up, he is thrown out; on a deep
    // one he scores.
    assert_eq!(
        tag_up_with(RunnerCall::Send, at(50.0), &on_third, 0, &f, &r),
        TagUp::ThrownOut
    );
    assert_eq!(
        tag_up_with(RunnerCall::Send, at(80.0), &on_third, 0, &f, &r),
        TagUp::Scores
    );
    // Nobody on third, or two out: there is no tag-up to send.
    assert_eq!(
        tag_up_with(RunnerCall::Send, at(80.0), &with(&[1]), 0, &f, &r),
        TagUp::Hold
    );
    assert_eq!(
        tag_up_with(RunnerCall::Send, at(80.0), &on_third, 2, &f, &r),
        TagUp::Hold
    );
    // resolve_catch carries the order through.
    assert_eq!(
        resolve_catch(at(50.0), &on_third, 0, false, RunnerCall::Send, &f, &r),
        OutKind::Fly {
            deep: false,
            tag: TagUp::ThrownOut
        }
    );
}

fn neutral_outs(
    pos: Vec3,
    t: f32,
    target: usize,
    bases: &Bases,
    outs: u32,
    f: &FieldSpec,
    r: &Ruleset,
) -> Outcome {
    resolve_thrown(
        pos,
        t,
        0.0,
        target,
        bases,
        false,
        outs,
        RunnerCall::Neutral,
        f,
        r,
    )
}

// ── Aimed-base selection ──────────────────────────────────────────────────

#[test]
fn aim_maps_the_diamond_to_the_stick() {
    let f = std_field();
    // Screen right = first, up = second, left = third, down = home.
    assert_eq!(aimed_base(Vec2::new(1.0, 0.0), &f), Some(0));
    assert_eq!(aimed_base(Vec2::new(0.0, 1.0), &f), Some(1));
    assert_eq!(aimed_base(Vec2::new(-1.0, 0.0), &f), Some(2));
    assert_eq!(aimed_base(Vec2::new(0.0, -1.0), &f), Some(f.base_count()));
}

#[test]
fn centred_stick_selects_nothing() {
    assert_eq!(aimed_base(Vec2::new(0.2, 0.1), &std_field()), None);
}

// ── Front-yard live play ──────────────────────────────────────────────────

fn yard() -> (FieldSpec, Ruleset) {
    (VariantId::FrontYard.field(), VariantId::FrontYard.rules())
}

#[test]
fn front_yard_infield_out_is_a_peg() {
    let (f, r) = yard();
    assert_eq!(
        resolve_gathered(Vec3::new(0.0, 0.0, 4.0), 0.4, &Bases::default(), &f, &r),
        Outcome::Out(OutKind::Pegged)
    );
}

// ── Runner speed ──────────────────────────────────────────────────────────

#[test]
fn a_fast_batter_beats_out_grounders_a_slow_one_does_not() {
    // Sweep the gather time on a grounder to short: safety is monotone in
    // speed (whoever is safe, everyone faster is too), and a band of
    // throws exists that only the fast man beats.
    let (f, r) = (std_field(), std_rules());
    let pos = Vec3::new(7.0, 0.0, 28.0);
    let at = |speed: u8, t: f32| {
        let mut b = empty();
        b.set_batter(Runner { speed });
        matches!(neutral(pos, t, 0, &b, &f, &r), Outcome::Hit(_))
    };
    let mut only_fast = 0;
    for i in 0..120 {
        let t = 0.5 + i as f32 * 0.025;
        let (slow, avg, fast) = (at(30, t), at(50, t), at(70, t));
        assert!(!slow || avg, "t={t}");
        assert!(!avg || fast, "t={t}");
        only_fast += (fast && !avg) as u32;
    }
    assert!(only_fast > 0, "speed never decided a grounder");
}

#[test]
fn a_fast_runner_takes_the_extra_base_a_slow_one_holds() {
    // A single to right-centre: the same read goes for a burner on first
    // and holds for a station-to-station runner.
    let f = std_field();
    let pos = Vec3::new(-20.0, 0.0, 70.0);
    let read = |speed: u8, t: f32| {
        let mut b = empty();
        b.put(0, Some(Runner { speed }));
        read_extra_base(pos, t, 0.0, &b, 1, 1, false, &f, &pace())
            .unwrap()
            .go
    };
    let mut only_fast = 0;
    for i in 0..120 {
        let t = 1.0 + i as f32 * 0.05;
        assert!(!read(30, t) || read(50, t), "t={t}");
        assert!(!read(50, t) || read(70, t), "t={t}");
        only_fast += (read(70, t) && !read(50, t)) as u32;
    }
    assert!(only_fast > 0, "speed never decided an extra base");
}

// ── Throwing errors ───────────────────────────────────────────────────────

#[test]
fn only_a_long_hurried_throw_sails() {
    assert!(throw_sails(ERROR_HURRY_SECS - 0.01, ERROR_THROW_M + 1.0));
    assert!(!throw_sails(ERROR_HURRY_SECS + 0.01, ERROR_THROW_M + 1.0));
    assert!(!throw_sails(ERROR_HURRY_SECS - 0.01, ERROR_THROW_M - 1.0));
}

/// The calls a gather at `pos` gets as the fielder takes longer and longer
/// to get rid of it, with repeats collapsed.
fn calls_as_the_throw_slows(pos: Vec3) -> Vec<Outcome> {
    let mut calls: Vec<Outcome> = Vec::new();
    for i in 0..400 {
        let call = neutral(
            pos,
            i as f32 * 0.01,
            0,
            &empty(),
            &std_field(),
            &std_rules(),
        );
        if calls.last() != Some(&call) {
            calls.push(call);
        }
    }
    calls
}

#[test]
fn a_deep_short_throw_sails_only_when_hurried() {
    // Deep in the hole at short: a sure out, then a hurried throw that
    // sails, then too late for any throw — a single.
    assert_eq!(
        calls_as_the_throw_slows(Vec3::new(12.0, 0.0, 33.0)),
        vec![
            Outcome::Out(OutKind::Ground),
            Outcome::ThrowingError,
            Outcome::Hit(1)
        ]
    );
}

#[test]
fn a_short_throw_from_second_never_sails() {
    assert_eq!(
        calls_as_the_throw_slows(Vec3::new(-14.0, 0.0, 30.0)),
        vec![Outcome::Out(OutKind::Ground), Outcome::Hit(1)]
    );
}

// ── Per-leg base paths ────────────────────────────────────────────────────

#[test]
fn a_longer_first_leg_turns_a_close_play_at_first_into_an_out() {
    // A grounder gathered at short: on a regulation diamond the batter's
    // time to first is fixed by the 90 ft leg. Stretch only the plate-to-
    // first leg (first base pushed out along its line, the rest unchanged)
    // and the same gather beats him — the race reads the leg he actually
    // runs, not the first leg times a count.
    let rules = std_rules();
    let mut field = std_field();
    let pos = Vec3::new(8.0, 0.0, 28.0);
    let bases = Bases::default();
    // The gather time at which the regulation race is a dead heat, plus a
    // hair so the batter is (just) safe.
    let mut gather = 0.0;
    while matches!(
        resolve_gathered(pos, gather, &bases, &field, &rules),
        Outcome::Out(_)
    ) {
        gather += 0.01;
    }
    assert!(matches!(
        resolve_gathered(pos, gather, &bases, &field, &rules),
        Outcome::Hit(_)
    ));
    field.base_positions[0] *= 1.3;
    assert!(
        matches!(
            resolve_gathered(pos, gather, &bases, &field, &rules),
            Outcome::Out(_)
        ),
        "a 30% longer leg to first is an out at the same gather"
    );
}

// ── Peg-outs (yard rules) ─────────────────────────────────────────────────

#[test]
fn a_quick_gather_pegs_the_batter_off_his_post() {
    let (field, rules) = yard();
    let play = resolve_peg(
        Vec3::new(-6.0, 0.0, 5.0),
        0.4,
        &Bases::new(3),
        false,
        &field,
        &rules,
    );
    assert_eq!(play.outcome, Outcome::Out(OutKind::Pegged));
    assert!(play.peg);
    // The ball meets him on the leg from the plate to the first post.
    let first = field.bag(0);
    let along = play.aim.length() + play.aim.distance(first);
    assert!((along - first.length()).abs() < 0.05, "{:?}", play.aim);
}

#[test]
fn a_slow_gather_lets_the_batter_reach_his_post() {
    let (field, rules) = yard();
    let play = resolve_peg(
        Vec3::new(-6.0, 0.0, 5.0),
        4.0,
        &Bases::new(3),
        false,
        &field,
        &rules,
    );
    // Safe at first; whatever happens rounding it is another leg.
    assert_ne!(play.outcome, Outcome::Out(OutKind::Pegged), "{play:?}");
}

#[test]
fn a_peg_out_of_range_is_no_peg() {
    let (field, mut rules) = yard();
    // The quick gather that pegs the batter from 6 m, with an arm that
    // can't reach him: he makes his post.
    let pos = Vec3::new(-6.0, 0.0, 5.0);
    rules.counts.peg_range_m = 3.0;
    let play = resolve_peg(pos, 0.4, &Bases::new(3), false, &field, &rules);
    assert!(!play.peg, "{play:?}");
    assert!(matches!(play.outcome, Outcome::Hit(_)));
}

#[test]
fn the_lead_forced_runner_is_pegged_first() {
    let (field, rules) = yard();
    // Runner on first: he must leave his post for second; the throw from
    // near the right fence gets him, and the batter is safe at first.
    let bases = with(&[0]);
    let play = resolve_peg(
        Vec3::new(-11.0, 0.0, 6.0),
        0.3,
        &bases,
        false,
        &field,
        &rules,
    );
    assert_eq!(
        play.outcome,
        Outcome::FieldersChoice { out_base: 1 },
        "{play:?}"
    );
    assert!(play.peg);
}

#[test]
fn peg_mode_routes_the_thrown_call_through_the_peg() {
    let (field, rules) = yard();
    let pos = Vec3::new(-6.0, 0.0, 5.0);
    let bases = Bases::new(3);
    let peg = resolve_peg(pos, 0.4, &bases, false, &field, &rules).outcome;
    // Whatever bag the thrower named, the yard calls the peg.
    for target in 0..=field.base_count() {
        let thrown = resolve_thrown(
            pos,
            0.4,
            0.0,
            target,
            &bases,
            false,
            0,
            RunnerCall::Neutral,
            &field,
            &rules,
        );
        assert_eq!(thrown, peg);
    }
}

#[test]
fn a_fielder_beside_the_fence_pegs_the_batter_between_posts() {
    let (field, rules) = yard();
    // Just outside the right fence, level with the first-to-second leg: a
    // gather late enough that a throw to the next post can't beat him can
    // still be quick enough that a throw *at* him, mid-leg, does.
    let pos = Vec3::new(-14.0, 0.0, 6.0);
    let stretched = (0..80)
        .map(|i| resolve_peg(pos, i as f32 * 0.1, &Bases::new(3), false, &field, &rules))
        .find(|p| matches!(p.outcome, Outcome::Out(OutKind::Stretching { .. })))
        .expect("some gather pegs him rounding a post");
    assert!(stretched.peg);
    let Outcome::Out(OutKind::Stretching { advanced }) = stretched.outcome else {
        unreachable!()
    };
    // Hit on the leg he was running, off both posts.
    let (from, to) = (
        field.bag(advanced as usize - 1),
        field.bag(advanced as usize),
    );
    let along = (stretched.aim - from).length() + (to - stretched.aim).length();
    assert!((along - from.distance(to)).abs() < 0.05, "{stretched:?}");
    assert!(stretched.aim.distance(from) > 0.5 && stretched.aim.distance(to) > 0.5);
}

#[test]
fn an_overthrow_turns_outs_into_errors_and_gives_a_base() {
    assert_eq!(
        overthrown(Outcome::Out(OutKind::Ground), 3),
        Outcome::ThrowingError
    );
    assert_eq!(
        overthrown(Outcome::DoublePlay { out_base: 1 }, 3),
        Outcome::ThrowingError
    );
    assert_eq!(overthrown(Outcome::Hit(1), 3), Outcome::Hit(2));
    assert_eq!(overthrown(Outcome::Hit(3), 3), Outcome::Hit(3));
    let caught = OutKind::Fly {
        deep: false,
        tag: TagUp::Hold,
    };
    assert_eq!(
        overthrown(Outcome::Out(caught), 3),
        Outcome::Out(caught),
        "a catch is a catch"
    );
}
