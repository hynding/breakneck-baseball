//! Unit tests for [`super`] — infield duties.

use super::*;
use crate::game::variant::VariantId;

fn std() -> FieldSpec {
    VariantId::Standard.field()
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
        assert_eq!(set_spots(&yard, &bases, 0), yard.fielder_positions);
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
    assert_eq!(set_spots(&field, &empty, 0), field.fielder_positions);

    let mut on_first = Bases::new(3);
    on_first.set(0, true);
    let held = set_spot(&field, first, &on_first, 0);
    assert!(
        held.distance(field.bag(0)) < 1.0,
        "1B holds at the bag: {held:?}"
    );
    for mid in [second, short] {
        let spot = field.fielder_positions[mid];
        let dp = set_spot(&field, mid, &on_first, 1);
        assert!(
            dp.distance(field.bag(1)) < spot.distance(field.bag(1)) - 2.0,
            "double-play depth is nearer the bag"
        );
        // Two out: no double play to turn, back to normal depth.
        assert_eq!(set_spot(&field, mid, &on_first, 2), spot);
    }
    assert_eq!(
        set_spot(&field, third, &on_first, 0),
        field.fielder_positions[third]
    );

    // First and second: nobody to hold on (the bag ahead is full).
    let mut first_and_second = on_first.clone();
    first_and_second.set(1, true);
    assert_eq!(
        set_spot(&field, first, &first_and_second, 0),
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
    assert_eq!(cover_for(&field, 0, right, Some(First)), Some(Second));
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
