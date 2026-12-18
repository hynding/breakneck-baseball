//! Unit tests for [`super`]: the runner rigs.

use super::*;

#[test]
fn a_runner_slides_only_where_there_is_a_play_on_him() {
    // A throw to second: the runner stopping there slides.
    assert!(slides_into(1, &[1], true, false));
    // No throw to third: he comes in standing.
    assert!(!slides_into(2, &[1], true, false));
    // Rounding the bag, not stopping: no slide.
    assert!(!slides_into(1, &[1], false, false));
}

#[test]
fn a_batter_runs_through_first_and_a_runner_slides_home() {
    // The throw across the diamond beats him or it does not; either way he
    // runs through the bag.
    assert!(!slides_into(0, &[0], true, true));
    // Doubled off: diving back into first with the throw coming.
    assert!(slides_into(0, &[0], true, false));
    // A play at the plate (bag index = base count, 3 on a diamond).
    assert!(slides_into(3, &[3], true, false));
}
