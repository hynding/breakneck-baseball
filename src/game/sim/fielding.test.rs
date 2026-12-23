use super::*;
#[test]
fn a_bag_backup_stands_behind_the_bag_on_the_throws_line() {
    let field = crate::game::variant::VariantId::Standard.field();
    // A grounder gathered at short: the throw goes across to first, so the
    // backup is past first, in line with the throw.
    let from = Vec3::new(8.0, 0.0, 34.0);
    let first = cover_pos(&field, 0);
    let spot = bag_backup_spot(&field, 0, from);
    let throw = (first - from).normalize();
    let past = spot - first;
    assert!((past.length() - BAG_BACKUP_DEPTH).abs() < 0.5, "{past:?}");
    assert!(
        past.normalize().dot(throw) > 0.95,
        "not on the line: {past:?}"
    );
    // First is the bag to back up on a grounder; second on a ball to the outfield.
    assert_eq!(backup_order(true)[0], 0);
    assert_eq!(backup_order(false)[0], 1);
}

#[test]
fn the_pitcher_breaks_toward_first_on_a_grounder_to_the_right_side() {
    let field = crate::game::variant::VariantId::Standard.field();
    let rubber = Vec3::new(0.0, 0.85, field.pitch_distance);
    let first = cover_pos(&field, 0);
    let right_side = Vec3::new(first.x * 0.8, 0.0, 28.0);
    let to = pitcher_break(&field, rubber, right_side, true);
    assert!((to - rubber).length() <= PITCHER_BREAK + 1e-3);
    assert!((to - rubber).normalize().dot((first - rubber).normalize()) > 0.9);
    // A ball to the outfield sends him toward the third-base line instead.
    let deep = Vec3::new(-10.0, 0.0, 90.0);
    let to = pitcher_break(&field, rubber, deep, false);
    assert!(to.x * first.x < 0.0 && to.z < rubber.z, "{to:?}");
}

#[test]
fn the_man_coming_in_has_priority_over_the_man_going_back() {
    // Play test 2026-12-19: a liner up the middle landing ~70 m out. The
    // second baseman (44 m deep) and the centre fielder (97 m) were a dead
    // heat to it, the second baseman won on his grades, ran out, and the
    // centre fielder backed him up as the ball rolled right past him.
    let pace = PaceTuning::default();
    let landing = Vec3::new(-3.0, 0.0, 70.0);
    let second = Vec3::new(-7.0, 0.0, 44.0);
    let centre = Vec3::new(0.0, 0.0, 97.0);
    assert!(
        call_off_penalty(second, landing) > 0.0,
        "the 2B is going back"
    );
    assert_eq!(
        call_off_penalty(centre, landing),
        0.0,
        "the CF is coming in"
    );
    let race =
        |from: Vec3| rules::catch_time(from, landing, &pace) + call_off_penalty(from, landing);
    assert!(race(centre) < race(second));
    // A ball right at an infielder stays his: no handicap for a step back.
    assert_eq!(call_off_penalty(second, second + Vec3::Z * 2.0), 0.0);
}
