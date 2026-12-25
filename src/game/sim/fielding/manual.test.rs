use super::*;
use crate::game::variant::VariantId;

const STILL: Vec3 = Vec3::ZERO;

#[test]
fn a_ball_going_by_is_dived_for() {
    // A grounder crossing 3 m to his side.
    let ball = Vec3::new(3.0, 0.2, 26.0);
    let vel = Vec3::new(0.0, 0.0, 20.0);
    let man = Vec3::new(0.0, 0.0, 32.0);
    let (kind, dir) = read_lunge(ball, vel, man, STILL, Vec3::ZERO, ASSISTED_DIVE_MAX_M).unwrap();
    assert_eq!(kind, LungeKind::Dive);
    assert!(dir.x > 0.9, "dives at the ball: {dir:?}");
    // The stick picks the way when it points somewhere else.
    let (_, dir) = read_lunge(ball, vel, man, STILL, Vec3::NEG_X, ASSISTED_DIVE_MAX_M).unwrap();
    assert_eq!(dir, Vec3::NEG_X);
}

#[test]
fn a_routine_ball_or_a_far_one_is_not() {
    let man = Vec3::new(0.0, 0.0, 32.0);
    let vel = Vec3::new(0.0, 0.0, 20.0);
    // Right at him: he stays up, so an early press for the throw is safe.
    assert_eq!(
        read_lunge(Vec3::new(0.3, 0.2, 26.0), vel, man, STILL, Vec3::ZERO, 7.0),
        None
    );
    // To his side, but he is already running to where it will be.
    let run = Vec3::new(7.0, 0.0, 0.0);
    assert_eq!(
        read_lunge(Vec3::new(2.1, 0.2, 26.0), vel, man, run, Vec3::ZERO, 7.0),
        None
    );
    // Across the diamond.
    assert_eq!(
        read_lunge(Vec3::new(20.0, 0.2, 26.0), vel, man, STILL, Vec3::ZERO, 7.0),
        None
    );
}

#[test]
fn a_liner_over_his_head_is_leaped_for_until_it_is_too_high() {
    let man = Vec3::new(0.0, 0.0, 32.0);
    let vel = Vec3::new(0.0, 0.0, 30.0);
    let at = |y: f32| read_lunge(Vec3::new(0.4, y, 28.0), vel, man, STILL, Vec3::ZERO, 7.0);
    assert_eq!(at(3.1), Some((LungeKind::Leap, Vec3::ZERO)));
    assert_eq!(at(6.0), None);
}

#[test]
fn a_lunge_reaches_further_and_then_not_at_all() {
    let man = Entity::PLACEHOLDER;
    let dive = Lunge {
        man,
        kind: LungeKind::Dive,
        at: 10.0,
        dir: Vec3::X,
    };
    assert!(dive.reach(10.2).gather > Reach::STANDING.gather);
    assert_eq!(
        dive.reach(10.9).gather,
        0.0,
        "on the ground he fields nothing"
    );
    assert!(dive.up_at() > 10.9);
    let leap = Lunge {
        kind: LungeKind::Leap,
        ..dive
    };
    assert!(leap.reach(10.2).height > Reach::STANDING.height);
    assert!(leap.up_at() < dive.up_at());
}

#[test]
fn a_held_throw_is_harder_and_then_wild() {
    assert_eq!(throw_power(0.0, 40.0), (1.0, false));
    let (hard, wild) = throw_power(0.4, 40.0);
    assert!(hard > 1.0 && !wild);
    assert!(throw_power(0.8, 40.0).1, "held too long");
    assert!(!throw_power(0.8, 8.0).1, "a short toss doesn't get away");
}

#[test]
fn a_throw_goes_on_the_release_with_the_last_way_the_stick_pointed() {
    let press = TeamIntent {
        action: true,
        action_held: true,
        aim: Vec2::X,
        ..default()
    };
    let hold = TeamIntent {
        action: false,
        aim: Vec2::ZERO,
        ..press
    };
    let mut charge = None;
    assert_eq!(Charge::follow(&mut charge, &press, 5.0, 0.0), None);
    assert_eq!(Charge::follow(&mut charge, &hold, 5.2, 0.0), None);
    let (aim, held) = Charge::follow(&mut charge, &TeamIntent::default(), 5.4, 0.0).unwrap();
    assert_eq!(aim, Vec2::X);
    assert!((held - 0.4).abs() < 1e-4);
    assert_eq!(charge, None);

    // A press with no hold behind it (a script's) goes at once.
    let tap = TeamIntent {
        action: true,
        aim: Vec2::Y,
        ..default()
    };
    assert_eq!(
        Charge::follow(&mut charge, &tap, 6.0, 0.0),
        Some((Vec2::Y, 0.0))
    );

    // From the ground it waits until he is up.
    assert_eq!(Charge::follow(&mut charge, &tap, 7.0, 7.5), None);
    assert_eq!(
        Charge::follow(&mut charge, &TeamIntent::default(), 7.6, 7.5),
        Some((Vec2::Y, 0.0))
    );
}

#[test]
fn the_cutoff_man_is_in_the_line_and_nearer_home() {
    let field = VariantId::Standard.field();
    let from = Vec3::new(20.0, 0.0, 95.0);
    let mut world = World::new();
    let men: Vec<(Entity, Vec3)> = [
        Vec3::new(8.0, 0.0, 60.0),    // in the line
        Vec3::new(-19.0, 0.0, 19.0),  // on first
        Vec3::new(-10.0, 0.0, 100.0), // another outfielder
    ]
    .map(|p| (world.spawn_empty().id(), p))
    .to_vec();
    assert_eq!(
        cutoff_man(from, &field, men.iter().copied()),
        Some(men[0].0)
    );
    // Nobody relays for a man already in close.
    assert_eq!(
        cutoff_man(Vec3::new(5.0, 0.0, 12.0), &field, men.iter().copied()),
        None
    );
}

#[test]
fn stepping_on_a_forced_bag_in_time_is_the_out() {
    let field = VariantId::Standard.field();
    let rules = VariantId::Standard.rules();
    let empty = rules::Bases::new(field.base_count());
    let first = cover_pos(&field, 0);
    let step = |at: Vec3, now: f32, bases: &rules::Bases| {
        step_on_bag(at, now, 0.0, bases, false, 0, &field, &rules)
    };
    assert_eq!(step(first, 2.0, &empty).map(|(b, _)| b), Some(0));
    assert_eq!(step(first, 9.0, &empty), None, "the batter is there");
    assert_eq!(step(first + Vec3::Z * 3.0, 2.0, &empty), None, "off it");
    // Second is only a force with a man on first.
    let second = cover_pos(&field, 1);
    assert_eq!(step(second, 2.0, &empty), None);
    let mut on_first = rules::Bases::new(field.base_count());
    on_first.set(0, true);
    assert_eq!(step(second, 2.0, &on_first).map(|(b, _)| b), Some(1));
}
