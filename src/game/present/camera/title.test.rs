//! Unit tests for [`super`] — the title camera's lap of the park.

use super::*;
use crate::game::variant::VariantId;

/// Every frame of the lap keeps the eye over the stands, above the
/// field, and looking down at the infield, in every park.
#[test]
fn the_lap_clears_the_stands_and_looks_at_the_infield() {
    for id in [VariantId::Standard, VariantId::FrontYard] {
        let field = id.field();
        for i in 0..=240 {
            let t = LAP_SECS * i as f32 / 240.0;
            let (eye, look, fov) = title_shot(t, &field, false);
            assert!(
                eye.y >= stands_height_under(eye, &field) + STANDS_CLEARANCE - 1e-3,
                "{id:?} t={t}: eye {eye} is in the stands"
            );
            assert!(eye.y >= MIN_HEIGHT - 1e-3, "{id:?} t={t}: too low");
            assert!(look.y < eye.y, "{id:?} t={t}: looks down");
            assert!(look.z > 0.0 && look.z < field.pitch_distance * 2.0);
            assert!(fov > 0.5 && fov < 1.2);
        }
    }
}

/// The lap is smooth: one 60 Hz frame never moves the eye more than a
/// few centimetres — no pops as it climbs over the stands.
#[test]
fn the_lap_never_jumps() {
    let field = VariantId::Standard.field();
    let dt = 1.0 / 60.0;
    let mut last = title_shot(0.0, &field, false).0;
    let mut t = dt;
    while t < LAP_SECS {
        let eye = title_shot(t, &field, false).0;
        assert!(
            eye.distance(last) < 0.25,
            "t={t}: the eye jumped {} m",
            eye.distance(last)
        );
        last = eye;
        t += dt;
    }
}

/// Reduce motion holds one frame.
#[test]
fn reduce_motion_holds_still() {
    let field = VariantId::Standard.field();
    assert_eq!(
        title_shot(0.0, &field, true),
        title_shot(40.0, &field, true)
    );
}
