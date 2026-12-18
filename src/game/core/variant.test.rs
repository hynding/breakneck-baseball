//! Unit tests for [`super`] — the variant module.

use super::*;
use crate::game::field::BASE_DISTANCE;

#[test]
fn pace_defaults_match_legacy_constants() {
    let p = PaceTuning::default();
    assert_eq!(p.pitch_speed_scale, 1.0);
    assert_eq!(p.runner_speed, 7.5);
    assert_eq!(p.fielder_speed, 7.0);
    assert_eq!(p.reaction_secs, 0.35);
    assert_eq!(p.throw_speed, 27.0);
    assert_eq!(p.throw_transfer_secs, 0.5);
    assert_eq!(p.relay_transfer_secs, 0.3);
    assert_eq!(p.hit_and_run_jump_secs, 1.6);
    assert_eq!(p.stretch_grace_secs, 0.9);
    assert_eq!(p.runner_margin_secs, 0.35);
    assert_eq!(p.result_secs, 1.2);
    assert_eq!(p.pickoff_cooldown_secs, 0.9);
    assert_eq!(p.auto_throw_delay_secs, 0.6);
}

#[test]
fn standard_matches_regulation_baseball() {
    let (r, f) = (VariantId::Standard.rules(), VariantId::Standard.field());
    assert_eq!(
        (
            r.counts.balls_per_walk,
            r.counts.strikes_per_out,
            r.counts.outs_per_half,
            r.counts.innings
        ),
        (4, 3, 3, 9)
    );
    assert!(!r.counts.peg_outs);
    assert_eq!(f.base_count(), 3);
    assert_eq!(f.pitch_distance, 18.44);
    assert_eq!(f.scenery, Scenery::Stadium);
    // First base is 90 ft (27.43 m) from home, and every base path is 90 ft.
    assert!((f.base_positions[0].length() - BASE_DISTANCE).abs() < 0.01);
    for pair in f.base_positions.windows(2) {
        assert!(((pair[1] - pair[0]).length() - BASE_DISTANCE).abs() < 0.01);
    }
    // Second base straight out along +Z at the full diamond diagonal
    // (127 ft 3 3/8 in ≈ 38.79 m).
    assert!((f.base_positions[1] - Vec3::new(0.0, 0.0, 38.79)).length() < 0.01);
    // Screen convention: the behind-home camera renders −X on screen
    // right, so first base is at −X and third at +X.
    assert!(f.base_positions[0].x < 0.0 && f.base_positions[2].x > 0.0);
}

#[test]
fn front_yard_is_four_posts_with_pegging() {
    let (r, f) = (VariantId::FrontYard.rules(), VariantId::FrontYard.field());
    assert!(r.counts.peg_outs);
    assert!(r.counts.peg_range_m > 0.0);
    assert_eq!(r.counts.innings, 3);
    // Three posts to round, and the fourth where the run scores.
    assert_eq!(f.base_count(), 3);
    assert!(f.score_post.is_some());
    assert_eq!(f.fielder_positions.len(), 3); // + the pitcher = 4-player team
    assert!(f.peg_radius > 0.0);
    assert_eq!(f.scenery, Scenery::FrontYard);
    // A softer ball: every contact grade leaves the bat slower.
    let std = VariantId::Standard.rules();
    assert!(r.batting.exit_perfect < std.batting.exit_perfect);
    assert!(r.batting.exit_solid < std.batting.exit_solid);
}

#[test]
fn innings_options_cycle_and_wrap() {
    assert_eq!(next_innings(1), 3);
    assert_eq!(next_innings(3), 6);
    assert_eq!(next_innings(6), 9);
    assert_eq!(next_innings(9), 1);
}

#[test]
fn unknown_innings_value_restarts_the_cycle() {
    assert_eq!(next_innings(2), 1);
}

#[test]
fn variant_cycle_visits_all_and_wraps() {
    assert_eq!(VariantId::Standard.next(), VariantId::FrontYard);
    assert_eq!(VariantId::FrontYard.next(), VariantId::Standard);
}

#[test]
fn duel_framing_sits_behind_home_looking_out() {
    for id in [VariantId::Standard, VariantId::FrontYard] {
        let f = id.field();
        assert!(f.duel_eye.z < 0.0 && f.duel_target.z > 0.0);
        assert!(
            f.duel_eye.z > f.broadcast_eye.z,
            "duel eye must be closer to the plate than the wide framing"
        );
        // Catcher's-eye height: the rig crouches to about 1.44 m (see
        // the comment on `duel_eye` above), well below both a standing
        // eye line and the old high broadcast-style duel camera
        // (y=2.3/2.2) — this guards against a regression back to that.
        assert!(
            f.duel_eye.y > 0.9 && f.duel_eye.y < 1.6,
            "duel eye should sit at crouched-catcher eye height, not a standing/overhead one"
        );
    }
}

#[test]
fn behind_pitcher_framing_looks_back_at_the_plate_from_the_mound() {
    for id in [VariantId::Standard, VariantId::FrontYard] {
        let f = id.field();
        // The eye sits out past the rubber, looking back down the pipe
        // toward home — the mirror image of the duel/batting views.
        assert!(
            f.behind_pitcher_eye.z > f.pitch_distance,
            "behind-pitcher eye must stand behind the rubber, not in front of it"
        );
        assert!(
            f.behind_pitcher_target.z <= 0.0,
            "behind-pitcher target must look toward (or at) the plate"
        );
        assert!(f.behind_pitcher_eye.z > f.behind_pitcher_target.z);
    }
}

#[test]
fn diff_literal_is_empty_at_defaults() {
    assert_eq!(
        VariantId::Standard
            .rules()
            .diff_literal(VariantId::Standard),
        ""
    );
}

#[test]
fn diff_literal_lists_only_changed_fields() {
    let mut r = VariantId::Standard.rules();
    r.batting.perfect_ms = 48.0;
    r.pace.runner_speed = 8.0;
    let s = r.diff_literal(VariantId::Standard);
    assert!(s.contains("batting.perfect_ms: 48.0,"));
    assert!(s.contains("pace.runner_speed: 8.0,"));
    assert!(!s.contains("solid_ms"));
    assert!(s.starts_with("// VariantId::Standard overrides:"));
}

/// `diff_literal`'s `diff!` field list is hand-maintained and can
/// silently miss a field added to `Ruleset` (or a sub-struct) in the
/// future. Guard it with reflection instead of a second hand-maintained
/// list: flip every leaf field `Ruleset` reflects away from its default,
/// and require `diff_literal` to emit exactly that many lines. A field
/// missing a `diff!` arm shows up as a line-count mismatch here.
#[test]
fn diff_literal_covers_every_reflected_field() {
    use bevy::reflect::{PartialReflect, ReflectMut, ReflectRef};

    fn count_leaf_fields(value: &dyn PartialReflect) -> usize {
        match value.reflect_ref() {
            ReflectRef::Struct(s) => (0..s.field_len())
                .map(|i| count_leaf_fields(s.field_at(i).unwrap()))
                .sum(),
            _ => 1,
        }
    }

    fn perturb_every_field(value: &mut dyn PartialReflect) {
        match value.reflect_mut() {
            ReflectMut::Struct(s) => {
                for i in 0..s.field_len() {
                    perturb_every_field(s.field_at_mut(i).unwrap());
                }
            }
            _ => {
                if let Some(v) = value.try_downcast_mut::<f32>() {
                    *v += 1.0;
                } else if let Some(v) = value.try_downcast_mut::<u32>() {
                    *v += 1;
                } else if let Some(v) = value.try_downcast_mut::<bool>() {
                    *v = !*v;
                } else {
                    panic!(
                        "diff_literal completeness test: unhandled leaf field type on \
                         Ruleset; add a case to perturb_every_field (and a matching \
                         diff! arm in diff_literal)"
                    );
                }
            }
        }
    }

    let expected = count_leaf_fields(VariantId::Standard.rules().as_partial_reflect());

    let mut all_changed = VariantId::Standard.rules();
    perturb_every_field(all_changed.as_partial_reflect_mut());

    let diff = all_changed.diff_literal(VariantId::Standard);
    let emitted = diff.lines().filter(|l| !l.starts_with("//")).count();

    assert_eq!(
        emitted, expected,
        "diff_literal emitted {emitted} line(s) but Ruleset reflects {expected} leaf \
         field(s) — a field is missing a diff! arm in diff_literal"
    );
}

#[test]
fn batting_zoom_framing_sits_behind_home_looking_toward_the_pitcher() {
    for id in [VariantId::Standard, VariantId::FrontYard] {
        let f = id.field();
        // Same plate-corridor orientation as the duel view: eye behind
        // home (z<0), target out toward the mound (z>0).
        assert!(f.batting_zoom_eye.z < 0.0 && f.batting_zoom_target.z > 0.0);
        // "Beside" the batter's box, not dead centre like the duel/pitcher
        // views — this is what makes it a distinct framing.
        assert!(f.batting_zoom_eye.x.abs() > 0.1);
    }
}

/// The per-outcome result table (TODO 101): every beat gets a positive hold,
/// a taken ball is the shortest (the quietest event in the game), strike
/// three holds longer than a strike, and batted balls / pickoffs keep the
/// classic `result_secs` dial.
#[test]
fn result_pause_table_orders_the_beats() {
    use crate::game::flow::ResultBeat;
    let pace = PaceTuning::default();
    let secs = |b| pace.result_secs_for(b);
    for beat in [
        ResultBeat::Ball,
        ResultBeat::Strike,
        ResultBeat::Foul,
        ResultBeat::Strikeout,
        ResultBeat::Walk,
        ResultBeat::Pickoff,
        ResultBeat::InPlay,
    ] {
        assert!(secs(beat) > 0.0, "{beat:?} must hold for a positive time");
    }
    assert!(secs(ResultBeat::Ball) <= secs(ResultBeat::Strike));
    assert!(secs(ResultBeat::Strike) < secs(ResultBeat::Strikeout));
    assert!(secs(ResultBeat::Strike) < secs(ResultBeat::Foul));
    assert_eq!(secs(ResultBeat::InPlay), pace.result_secs);
    assert_eq!(secs(ResultBeat::Pickoff), pace.result_secs);
}

#[test]
fn only_the_park_files_have_zones() {
    assert!(VariantId::Standard.field().zones.is_empty());
    assert!(VariantId::Standard.field().props.is_empty());
    assert!(!VariantId::FrontYard.field().zones.is_empty());
}

#[test]
fn every_built_in_park_file_parses() {
    for (name, text) in crate::game::park::PARK_FILES {
        let park = crate::game::park::parse_park(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!park.field.base_positions.is_empty(), "{name}");
        assert!(!park.name.is_empty(), "{name}");
    }
}

#[test]
fn front_yard_home_run_line_is_the_row_across_the_street() {
    use crate::game::park::ZoneOutcome;
    for zone in VariantId::FrontYard.field().zones {
        let across = zone.centroid().y > 40.0 && zone.name.starts_with("house");
        let backyard = zone.name == "backyards";
        let expect = if across || backyard {
            ZoneOutcome::HomeRun
        } else {
            ZoneOutcome::InPlay
        };
        assert_eq!(zone.outcome, expect, "{}", zone.name);
    }
}

#[test]
fn front_yard_backyards_start_behind_the_houses() {
    let zones = VariantId::FrontYard.field().zones;
    let backyard_z = zones
        .iter()
        .find(|z| z.name == "backyards")
        .unwrap()
        .footprint
        .iter()
        .map(|p| p.y)
        .fold(f32::INFINITY, f32::min);
    for z in zones.iter().filter(|z| z.name.starts_with("house")) {
        let back = z
            .footprint
            .iter()
            .map(|p| p.y)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(back <= backyard_z, "{} reaches z={back}", z.name);
    }
}

#[test]
fn the_yard_is_a_picket_fence_with_posts_for_bases() {
    use crate::game::park::Prop;
    let field = VariantId::FrontYard.field();
    let posts: Vec<_> = field
        .props
        .iter()
        .filter_map(|p| match p {
            Prop::Post { at, .. } => Some(Vec3::new(at.x, 0.0, at.y)),
            _ => None,
        })
        .collect();
    assert_eq!(posts.len(), 4, "a post at each corner");
    // Every base, and the scoring post, stands at a fence post.
    let score = field.score_post.expect("runs score at the home post");
    for bag in field.base_positions.iter().chain([&score]) {
        assert!(posts.iter().any(|p| p.distance(*bag) < 1e-3), "{bag:?}");
    }
    // The home post is the one nearest the plate.
    let nearest = posts
        .iter()
        .min_by(|a, b| a.length().total_cmp(&b.length()))
        .unwrap();
    assert!(nearest.distance(score) < 1e-3);
    // The pitcher's mat is outside the fence, on the sidewalk.
    let yard = field.zones.iter().find(|z| z.name == "the yard").unwrap();
    assert!(yard.fielders_out && !yard.solid);
    assert!(!yard.contains(Vec3::new(0.0, 0.5, field.pitch_distance)));
    // And so is every fielder.
    for f in &field.fielder_positions {
        assert!(!yard.contains(*f + Vec3::Y * 0.5), "{f:?}");
    }
}

#[test]
fn regulation_legs_are_all_ninety_feet() {
    let field = VariantId::Standard.field();
    for b in 0..=field.base_count() {
        assert!((field.leg_len(b) - BASE_DISTANCE).abs() < 1e-3, "leg {b}");
    }
    assert!((field.run_len(None, 3) - 4.0 * BASE_DISTANCE).abs() < 1e-2);
    assert!((field.run_len(Some(1), 2) - BASE_DISTANCE).abs() < 1e-3);
    assert_eq!(field.run_len(Some(2), 1), 0.0, "nothing to run backwards");
    assert_eq!(field.home_touch(), Vec3::ZERO);
    assert_eq!(field.bag(field.base_count()), Vec3::ZERO);
}

#[test]
fn front_yard_legs_are_measured_one_by_one() {
    let field = VariantId::FrontYard.field();
    // Plate → first post (-10,-1) is √101; up the side 14 m; across the far
    // fence 13 m; down the other side 14 m to the home post.
    let want = [101.0_f32.sqrt(), 14.0, 13.0, 14.0];
    for (b, w) in want.iter().enumerate() {
        assert!(
            (field.leg_len(b) - w).abs() < 1e-3,
            "leg {b}: {}",
            field.leg_len(b)
        );
    }
}

#[test]
fn a_score_post_moves_the_last_leg_not_the_plate() {
    let mut field = VariantId::Standard.field();
    let post = Vec3::new(2.0, 0.0, 1.0);
    field.score_post = Some(post);
    assert_eq!(field.home_touch(), post);
    assert_eq!(field.bag(field.base_count()), post);
    // The first leg still starts at the plate; the last ends at the post.
    assert!((field.leg_len(0) - BASE_DISTANCE).abs() < 1e-3);
    let last = field.base_positions[field.base_count() - 1];
    assert!((field.leg_len(field.base_count()) - (last - post).length()).abs() < 1e-4);
}

#[test]
fn team_size_is_the_fielders_plus_the_pitcher() {
    assert_eq!(VariantId::Standard.field().team_size(), 9);
    assert_eq!(VariantId::FrontYard.field().team_size(), 4);
}
