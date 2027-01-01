//! Unit tests for [`super`] — the menu module.

use super::*;

#[test]
fn row_labels_show_hotkeys_only_to_the_keyboard() {
    assert_eq!(
        row_label("F   Field", false, ActiveDevice::Keyboard),
        "  F   Field"
    );
    assert_eq!(
        row_label("F   Field", true, ActiveDevice::Gamepad),
        "> Field"
    );
    // Touch has no cursor, so no marker column either.
    assert_eq!(row_label("F   Field", true, ActiveDevice::Touch), "Field");
}

#[test]
fn each_device_reads_only_its_own_controls() {
    let pad = controls_hint(ActiveDevice::Gamepad);
    let keys = controls_hint(ActiveDevice::Keyboard);
    let touch = controls_hint(ActiveDevice::Touch);
    assert!(!pad.contains("WASD") && !pad.contains("Tap"));
    assert!(!keys.contains("D-pad") && !keys.contains("Tap"));
    assert!(!touch.contains("WASD") && !touch.contains("D-pad"));
}

/// A keyboard, mouse or pad gets the compact authored menu; a phone gets
/// rows a thumb can hit, in either orientation.
#[test]
fn touch_menu_rows_are_thumb_sized() {
    use crate::game::ui::fit_scale;
    let desktop = Vec2::new(1280.0, 800.0);
    assert_eq!(
        menu_fit(ActiveDevice::Keyboard, desktop, fit_scale(desktop)),
        MenuFit::default()
    );
    assert_eq!(
        menu_fit(ActiveDevice::Gamepad, desktop, fit_scale(desktop)),
        MenuFit::default()
    );
    for (size, wide) in [
        (Vec2::new(844.0, 390.0), true),
        (Vec2::new(390.0, 844.0), false),
        (Vec2::new(667.0, 375.0), true),
        (Vec2::new(375.0, 667.0), false),
        (Vec2::new(932.0, 430.0), true),
        (Vec2::new(1024.0, 768.0), false),
    ] {
        let scale = fit_scale(size);
        let fit = menu_fit(ActiveDevice::Touch, size, scale);
        assert_eq!(fit.wide, wide, "{size}");
        // On screen (CSS px): at least 30 px a row (the old list was 13 to
        // 20), and never more than the 44 px a thumb needs.
        let row = fit.row_min_px * scale;
        assert!((30.0..=44.01).contains(&row), "{size}: row {row} px");
        assert!(fit.option_font_px * scale >= 11.5, "{size}: type");
        // The list still fits the screen's height.
        let stacked = if wide { 5.0 } else { 10.0 };
        assert!(
            fit.row_min_px * stacked < size.y / scale,
            "{size}: the rows alone overflow"
        );
    }
}
