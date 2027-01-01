use super::*;

#[test]
fn controls_page_shows_only_the_device_in_use() {
    let throw = CONTROLS
        .iter()
        .find(|c| c.action == "Throw it")
        .expect("the pitch row");
    assert_eq!(
        control_line(throw, ActiveDevice::Keyboard, false),
        Some(("Throw it", "Space".to_string()))
    );
    assert_eq!(
        control_line(throw, ActiveDevice::Gamepad, false),
        Some(("Throw it", "A".to_string()))
    );
    assert_eq!(
        control_line(throw, ActiveDevice::Touch, false),
        Some(("Throw it", "Second finger".to_string()))
    );
    // Two on one keyboard: both players' keys.
    let (_, both) = control_line(throw, ActiveDevice::Keyboard, true).unwrap();
    assert!(both.starts_with("Space") && both.contains("Right Ctrl"));
}

#[test]
fn a_control_the_device_cannot_do_is_left_out_and_headings_stay() {
    let lead = CONTROLS
        .iter()
        .find(|c| c.action == "Stretch the lead")
        .unwrap();
    assert_eq!(control_line(lead, ActiveDevice::Touch, false), None);
    for device in [
        ActiveDevice::Keyboard,
        ActiveDevice::Gamepad,
        ActiveDevice::Touch,
    ] {
        assert_eq!(
            control_line(&CONTROLS[0], device, false),
            Some(("PITCHING", String::new()))
        );
        // No device is left with a heading and nothing under it.
        let mut under = 0;
        for row in CONTROLS {
            match control_line(row, device, false) {
                Some((_, b)) if b.is_empty() => under = 0,
                Some(_) => under += 1,
                None => {}
            }
        }
        assert!(under > 0, "{device:?}: the last group is empty");
    }
}

#[test]
fn the_board_opens_on_the_side_a_person_runs() {
    use crate::game::input::{InputSource, KeyScheme};
    let top = ScoreBoard {
        inning: 1,
        top_of_inning: true,
        ..Default::default()
    };
    let one_player = Controllers {
        home: InputSource::Keyboard(KeyScheme::Primary),
        away: InputSource::Cpu,
        ..Default::default()
    };
    // The CPU (away) bats in the top half: the board is still the player's.
    assert_eq!(managing_team(&top, &one_player), Team::Home);
    let two_players = Controllers {
        home: InputSource::Keyboard(KeyScheme::Primary),
        away: InputSource::Keyboard(KeyScheme::Secondary),
        ..Default::default()
    };
    assert_eq!(managing_team(&top, &two_players), Team::Away);
}
