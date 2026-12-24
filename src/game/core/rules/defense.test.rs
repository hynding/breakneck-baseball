//! Unit tests for [`super`] — infield duties.

use super::*;
use crate::game::variant::VariantId;

fn std() -> FieldSpec {
    VariantId::Standard.field()
}

fn sit(outs: u32) -> Situation {
    Situation {
        outs,
        late_and_close: false,
    }
}

#[test]
fn the_standard_defense_reads_as_nine_positions() {
    use Position::*;
    let roles = positions(&std()).expect("a regular defense");
    assert_eq!(
        roles,
        vec![
            Catcher, First, Second, Short, Third, Outfield, Outfield, Outfield
        ]
    );
}

#[test]
fn the_yard_has_no_positions() {
    let yard = VariantId::FrontYard.field();
    {
        assert!(positions(&yard).is_none());
        // ... and everyone sets at his spot whatever the situation.
        let mut bases = Bases::new(yard.base_count());
        bases.set(0, true);
        assert_eq!(set_spots(&yard, &bases, sit(0)), yard.fielder_positions);
    }
}

#[test]
fn the_first_baseman_holds_a_runner_on_and_the_middle_plays_for_two() {
    let field = std();
    let roles = positions(&field).unwrap();
    let first = fielder_at(&roles, Position::First).unwrap();
    let second = fielder_at(&roles, Position::Second).unwrap();
    let short = fielder_at(&roles, Position::Short).unwrap();
    let third = fielder_at(&roles, Position::Third).unwrap();

    let empty = Bases::new(3);
    assert_eq!(set_spots(&field, &empty, sit(0)), field.fielder_positions);

    let mut on_first = Bases::new(3);
    on_first.set(0, true);
    let held = set_spot(&field, first, &on_first, sit(0));
    assert!(
        held.distance(field.bag(0)) < 1.0,
        "1B holds at the bag: {held:?}"
    );
    for mid in [second, short] {
        let spot = field.fielder_positions[mid];
        let dp = set_spot(&field, mid, &on_first, sit(1));
        assert!(
            dp.distance(field.bag(1)) < spot.distance(field.bag(1)) - 2.0,
            "double-play depth is nearer the bag"
        );
        // Two out: no double play to turn, back to normal depth.
        assert_eq!(set_spot(&field, mid, &on_first, sit(2)), spot);
    }
    assert_eq!(
        set_spot(&field, third, &on_first, sit(0)),
        field.fielder_positions[third]
    );

    // First and second: nobody to hold on (the bag ahead is full).
    let mut first_and_second = on_first.clone();
    first_and_second.set(1, true);
    assert_eq!(
        set_spot(&field, first, &first_and_second, sit(0)),
        field.fielder_positions[first]
    );
}

#[test]
fn bags_are_covered_by_duty() {
    use Position::*;
    let field = std();
    let left = Vec3::new(20.0, 0.0, 30.0) * Vec3::new(field.bag(2).x.signum(), 1.0, 1.0);
    let right = Vec3::new(-left.x, 0.0, left.z);
    assert_eq!(cover_for(&field, 0, left, Some(Short)), Some(First));
    assert_eq!(cover_for(&field, 1, left, Some(Short)), Some(Second));
    assert_eq!(cover_for(&field, 1, right, Some(Second)), Some(Short));
    assert_eq!(cover_for(&field, 2, right, Some(Second)), Some(Third));
    assert_eq!(cover_for(&field, 3, left, None), Some(Catcher));
    // The man whose bag it is fields the ball: his partner has it.
    assert_eq!(cover_for(&field, 0, right, Some(First)), Some(Pitcher));
    assert_eq!(cover_for(&field, 2, left, Some(Third)), Some(Short));
    // The cutoff man is the one on the ball's side.
    assert_eq!(cutoff_for(&field, left), Short);
    assert_eq!(cutoff_for(&field, right), Second);
    let deep = Vec3::new(0.0, 0.0, 100.0);
    let cut = cutoff_spot(&field, deep);
    assert!(cut.z > field.bag(1).z && cut.z < deep.z);
}

#[test]
fn throws_from_the_battery_go_to_the_man_whose_bag_it_is() {
    assert_eq!(duel_cover(0, false), Some(Position::First));
    assert_eq!(duel_cover(1, true), Some(Position::Second));
    assert_eq!(duel_cover(1, false), Some(Position::Short));
    assert_eq!(duel_cover(2, true), Some(Position::Third));
}

#[test]
fn late_and_close_the_infield_comes_in_for_the_run_on_third() {
    let field = std();
    let roles = positions(&field).unwrap();
    let at = |p| fielder_at(&roles, p).unwrap();
    let late = Situation {
        outs: 1,
        late_and_close: true,
    };
    let mut third = Bases::new(3);
    third.set(2, true);
    let second_depth = field.bag(1).length();
    for mid in [at(Position::Second), at(Position::Short)] {
        let spot = set_spot(&field, mid, &third, late);
        assert!(
            spot.length() < second_depth,
            "in front of the base line: {spot:?}"
        );
        // Early, or two out: normal depth.
        assert_eq!(
            set_spot(&field, mid, &third, sit(1)),
            field.fielder_positions[mid]
        );
        let two_out = Situation { outs: 2, ..late };
        assert_eq!(
            set_spot(&field, mid, &third, two_out),
            field.fielder_positions[mid]
        );
    }
    for corner in [at(Position::First), at(Position::Third)] {
        let spot = set_spot(&field, corner, &third, late);
        assert!(spot.length() < field.fielder_positions[corner].length() - 3.0);
    }
    // A bunt situation brings the corners in, not the middle.
    let mut first = Bases::new(3);
    first.set(0, true);
    let bunt = Situation {
        outs: 0,
        late_and_close: true,
    };
    let third_base = at(Position::Third);
    assert!(
        set_spot(&field, third_base, &first, bunt).length()
            < field.fielder_positions[third_base].length() - 3.0
    );
    // ... while the first baseman still holds the runner on.
    assert!(set_spot(&field, at(Position::First), &first, bunt).distance(field.bag(0)) < 1.0);
}

#[test]
fn late_and_close_reads_the_scoreboard() {
    let mut score = ScoreBoard {
        inning: 7,
        home_runs: 3,
        away_runs: 2,
        ..Default::default()
    };
    assert!(Situation::of(&score, 9).late_and_close);
    score.home_runs = 5;
    assert!(!Situation::of(&score, 9).late_and_close);
    score.home_runs = 2;
    score.inning = 6;
    assert!(!Situation::of(&score, 9).late_and_close);
    // A three-inning game is late from the first.
    score.inning = 1;
    assert!(Situation::of(&score, 3).late_and_close);
}
