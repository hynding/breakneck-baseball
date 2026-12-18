//! Unit tests for [`super`] — the HUD.

use super::*;

fn score(inning: u32, top: bool, outs: u32) -> ScoreBoard {
    ScoreBoard {
        inning,
        top_of_inning: top,
        outs,
        home_runs: 2,
        away_runs: 1,
        ..Default::default()
    }
}

#[test]
fn outside_a_held_beat_the_hud_shows_the_rules_scoreboard() {
    let s = score(3, false, 1);
    assert_eq!(held_score(&s, false, 3), s);
}

#[test]
fn the_finished_top_half_stays_up_with_three_outs() {
    // The rules already moved to the bottom of the 3rd; the HUD still shows
    // the top of the 3rd, side retired, runs as they stand.
    let shown = held_score(&score(3, false, 0), true, 3);
    assert_eq!(
        (shown.inning, shown.top_of_inning, shown.outs),
        (3, true, 3)
    );
    assert_eq!((shown.away_runs, shown.home_runs), (1, 2));
}

#[test]
fn the_finished_bottom_half_stays_up_with_three_outs() {
    let shown = held_score(&score(4, true, 0), true, 3);
    assert_eq!(
        (shown.inning, shown.top_of_inning, shown.outs),
        (3, false, 3)
    );
}

#[test]
fn a_second_games_score_line_is_written_though_the_score_did_not_change() {
    let mut app = App::new();
    app.init_resource::<HudScore>()
        .add_systems(Update, update_score_text);
    let first = app.world_mut().spawn((ScoreText, Text::new(""))).id();
    app.update();
    app.update();
    // Back to the menu and into a new game: the HUD is spawned again, and
    // the resource still reads the same 0-0.
    app.world_mut().despawn(first);
    let second = app.world_mut().spawn((ScoreText, Text::new(""))).id();
    app.update();
    assert_eq!(
        app.world().get::<Text>(second).unwrap().0,
        "AWAY 0   HOME 0"
    );
}
