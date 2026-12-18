//! The words the umpire announces must be true of the play: the play test
//! of 2026-12-18 audited 16 CPU games and found 33 "FIELDER'S CHOICE" calls
//! where the batter never reached, 10 "DOUBLE PLAY!" calls with one out
//! made, and bases-loaded walks that hid their run.

use super::*;
use crate::game::variant::VariantId;

/// What one call announced: (text, follow-up line).
type Called = Vec<(String, Option<String>)>;

/// Runs `call` against a scoreboard with `outs` away and runners on `on`,
/// and returns what was announced.
fn announce(outs: u32, on: &[usize], call: impl Fn(&mut Umpire) + Send + Sync + 'static) -> Called {
    let mut app = App::new();
    app.add_message::<PlayBanner>();
    let rules = VariantId::Standard.rules();
    let mut bases = Bases::new(3);
    for &b in on {
        bases.set(b, true);
    }
    app.insert_resource(ScoreBoard {
        outs,
        ..Default::default()
    })
    .insert_resource(bases)
    .insert_resource(rules);
    app.add_systems(
        Update,
        move |mut score: ResMut<ScoreBoard>,
              mut bases: ResMut<Bases>,
              rules: Res<Ruleset>,
              mut banner: MessageWriter<PlayBanner>| {
            let mut ump = Umpire::new(&mut score, &mut bases, &rules, &mut banner);
            call(&mut ump);
        },
    );
    app.update();
    let messages = app.world().resource::<Messages<PlayBanner>>();
    messages
        .iter_current_update_messages()
        .map(|b| (b.text.clone(), b.follow_up.clone()))
        .collect()
}

#[test]
fn a_force_for_the_third_out_is_not_a_fielders_choice() {
    let fc = |ump: &mut Umpire| {
        ump.resolve_contact(Outcome::FieldersChoice { out_base: 1 }, false, false)
    };
    // One out: the runner is forced at second and the batter is on first.
    let called = announce(1, &[0], fc);
    assert_eq!(called[0].0, "FIELDER'S CHOICE");
    assert_eq!(called[0].1.as_deref(), Some("OUT 2"));
    // Two outs: the same force ends the half and the batter never reaches.
    let called = announce(2, &[0], fc);
    assert_eq!(called[0].0, "FORCE OUT");
    assert_eq!(called[0].1.as_deref(), Some("OUT 3"));
}

#[test]
fn a_double_play_takes_two_outs() {
    let dp =
        |ump: &mut Umpire| ump.resolve_contact(Outcome::DoublePlay { out_base: 1 }, false, false);
    let called = announce(0, &[0], dp);
    assert_eq!(called[0].0, "DOUBLE PLAY!");
    assert_eq!(called[0].1.as_deref(), Some("OUT 2"));
    // Turned with one away it ends the half, and it is still two outs.
    let called = announce(1, &[0], dp);
    assert_eq!(called[0].0, "DOUBLE PLAY!");
    assert_eq!(called[0].1.as_deref(), Some("OUT 3"));
    // With two away the force at second is the only out there is to get.
    let called = announce(2, &[0], dp);
    assert_eq!(called[0].0, "FORCE OUT");
    assert_eq!(called[0].1.as_deref(), Some("OUT 3"));
}

#[test]
fn a_bases_loaded_walk_announces_its_run() {
    let ball_four = |ump: &mut Umpire| {
        for _ in 0..4 {
            ump.add_ball();
        }
    };
    let called = announce(0, &[0, 1, 2], ball_four);
    let last = called.last().unwrap();
    assert_eq!(last.0, "WALK  +1");
    assert!(
        last.1.as_deref().is_some_and(|s| s.contains('1')),
        "the score line follows: {last:?}"
    );
    // Nobody forced home: a plain walk.
    let called = announce(0, &[0], ball_four);
    assert_eq!(called.last().unwrap().0, "WALK");
}
