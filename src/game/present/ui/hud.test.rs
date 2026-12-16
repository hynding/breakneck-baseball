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
