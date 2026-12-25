use super::*;
use crate::game::variant::VariantId;

const PHONES: [Vec2; 8] = [
    Vec2::new(390.0, 844.0),
    Vec2::new(844.0, 390.0),
    Vec2::new(390.0, 664.0),
    Vec2::new(750.0, 342.0),
    Vec2::new(320.0, 568.0),
    Vec2::new(568.0, 320.0),
    Vec2::new(1024.0, 768.0),
    Vec2::new(768.0, 1024.0),
];

fn every_park() -> Vec<VariantId> {
    let mut all = vec![VariantId::Standard];
    while all.last().unwrap().next() != VariantId::Standard {
        all.push(all.last().unwrap().next());
    }
    all
}

fn facts() -> ThumbFacts {
    ThumbFacts {
        batting: false,
        phase: Phase::PrePitch,
        busy: false,
        runner_can_go: true,
        walk_worth_it: true,
        anyone_on: true,
        fielding: FieldingControl::Manual,
        running: RunningControl::Manual,
        chasing: false,
        holding: false,
        deep: true,
    }
}

/// Every set of buttons the game can put up.
fn every_set() -> Vec<ThumbFacts> {
    let mut all = Vec::new();
    for batting in [false, true] {
        for phase in [Phase::PrePitch, Phase::WindUp, Phase::InPlay] {
            for (chasing, holding) in [(true, false), (false, true)] {
                all.push(ThumbFacts {
                    batting,
                    phase,
                    chasing,
                    holding,
                    ..facts()
                });
            }
        }
    }
    all
}

fn actions(f: &ThumbFacts) -> Vec<ThumbAction> {
    let field = VariantId::Standard.field();
    thumb_buttons(PHONES[0], f, &field)
        .iter()
        .map(|b| b.action)
        .collect()
}

#[test]
fn no_button_overlaps_another_or_the_rest_of_the_chrome() {
    for id in every_park() {
        let field = id.field();
        for size in PHONES {
            for f in every_set() {
                let up = thumb_buttons(size, &f, &field);
                assert!(up.len() <= MAX_THUMB_BUTTONS);
                for (i, a) in up.iter().enumerate() {
                    let r = a.rect.width() * 0.5;
                    let zone = thumb_zone_rect(size);
                    assert_eq!(zone.union(a.rect), zone, "{a:?} outside the corner");
                    for b in &up[i + 1..] {
                        let gap = a.rect.center().distance(b.rect.center());
                        assert!(
                            gap >= r + b.rect.width() * 0.5,
                            "{size}: {:?} and {:?} overlap",
                            a.action,
                            b.action
                        );
                    }
                    let pause = pause_button_rect(size);
                    let c = a.rect.center();
                    let near = c.clamp(pause.min, pause.max);
                    assert!(
                        near.distance(c) >= r,
                        "{size}: {:?} on the pause button",
                        a.action
                    );
                    if f.batting && f.phase.pre_contact() {
                        assert!(a.rect.intersect(pad_rect(size)).is_empty());
                        let swing = swing_button_rect(size);
                        assert!(
                            swing.center().distance(a.rect.center()) >= swing.width() * 0.5 + r
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_base_button_picks_its_own_base() {
    for id in every_park() {
        let field = id.field();
        for base in 0..=field.base_count() {
            assert_eq!(
                rules::aimed_base(aim_at_base(base, &field), &field),
                Some(base),
                "{id:?} base {base}"
            );
        }
    }
}

#[test]
fn the_buttons_match_what_can_be_done() {
    use ThumbAction::*;
    assert_eq!(actions(&facts()), [Pickoff, Walk]);
    assert_eq!(
        actions(&ThumbFacts {
            runner_can_go: false,
            walk_worth_it: false,
            ..facts()
        }),
        []
    );
    assert_eq!(
        actions(&ThumbFacts {
            batting: true,
            ..facts()
        }),
        [Steal, Bunt]
    );
    let live = ThumbFacts {
        phase: Phase::InPlay,
        chasing: true,
        ..facts()
    };
    assert_eq!(actions(&live), [Dive, Switch]);
    let held = ThumbFacts {
        chasing: false,
        holding: true,
        ..live
    };
    assert_eq!(
        actions(&held),
        [Throw(0), Throw(1), Throw(2), Throw(3), Cutoff]
    );
    assert_eq!(
        actions(&ThumbFacts {
            fielding: FieldingControl::Auto,
            ..held
        }),
        []
    );
    assert_eq!(
        actions(&ThumbFacts {
            batting: true,
            ..live
        }),
        [Send, Hold]
    );
    for (running, shown) in [
        (RunningControl::Assisted, &[][..]),
        (RunningControl::Manual, &[Send, Hold][..]),
    ] {
        let alone = ThumbFacts {
            batting: true,
            anyone_on: false,
            running,
            ..live
        };
        assert_eq!(actions(&alone), shown, "{running:?}");
    }
}
