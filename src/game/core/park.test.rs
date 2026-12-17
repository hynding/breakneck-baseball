use super::*;

fn house() -> Zone {
    Zone::block(
        "house",
        Vec3::new(0.0, 0.0, 44.0),
        Vec3::new(15.0, 6.8, 8.0),
        ZoneOutcome::HomeRun,
        true,
    )
}

#[test]
fn block_contains_its_inside_and_not_its_outside() {
    let z = house();
    assert!(z.contains(Vec3::new(0.0, 3.0, 44.0)));
    assert!(
        z.contains(Vec3::new(7.5, 6.8, 40.0)),
        "corner of the roof counts"
    );
    assert!(!z.contains(Vec3::new(0.0, 7.0, 44.0)), "above the roof");
    assert!(
        !z.contains(Vec3::new(0.0, 3.0, 39.0)),
        "in front of the house"
    );
    assert!(!z.contains(Vec3::new(8.0, 3.0, 44.0)), "beside the house");
}

#[test]
fn segment_into_the_front_wall_enters_at_the_wall() {
    let z = house();
    let t = z
        .segment_entry(Vec3::new(0.0, 3.0, 30.0), Vec3::new(0.0, 3.0, 50.0))
        .expect("hits the wall");
    // Front wall at z = 40: 10 m into a 20 m segment.
    assert!((t - 0.5).abs() < 1e-4, "t = {t}");
}

#[test]
fn segment_dropping_onto_the_roof_enters_through_the_top() {
    let z = house();
    let t = z
        .segment_entry(Vec3::new(0.0, 10.0, 44.0), Vec3::new(0.0, 0.0, 44.0))
        .expect("lands on the roof");
    // Roof at 6.8 m: 3.2 m of a 10 m drop.
    assert!((t - 0.32).abs() < 1e-4, "t = {t}");
}

#[test]
fn segment_over_the_roof_misses() {
    let z = house();
    assert_eq!(
        z.segment_entry(Vec3::new(0.0, 9.0, 30.0), Vec3::new(0.0, 8.0, 60.0)),
        None
    );
}

#[test]
fn thin_wall_stepped_over_in_one_tick_is_still_hit() {
    // A 10 cm picket fence a 40 m/s ball crosses in a third of a metre.
    let fence = Zone::block(
        "fence",
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(10.0, 1.0, 0.1),
        ZoneOutcome::HomeRun,
        true,
    );
    let a = Vec3::new(0.0, 0.5, 19.8);
    let b = Vec3::new(0.0, 0.5, 20.2);
    assert!(!fence.contains(a) && !fence.contains(b));
    let t = fence.segment_entry(a, b).expect("crosses the fence");
    assert!((t - 0.375).abs() < 1e-3, "t = {t}");
}

#[test]
fn segment_starting_inside_enters_at_zero() {
    let z = house();
    assert_eq!(
        z.segment_entry(Vec3::new(0.0, 1.0, 44.0), Vec3::new(0.0, 1.0, 80.0)),
        Some(0.0)
    );
}

#[test]
fn first_entry_picks_the_nearer_zone() {
    let zones = vec![
        Zone::block(
            "far",
            Vec3::new(0.0, 0.0, 60.0),
            Vec3::new(10.0, 5.0, 4.0),
            ZoneOutcome::HomeRun,
            true,
        ),
        Zone::block(
            "near",
            Vec3::new(0.0, 0.0, 30.0),
            Vec3::new(10.0, 1.0, 1.0),
            ZoneOutcome::InPlay,
            true,
        ),
    ];
    let (i, _) = first_entry(&zones, Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.5, 100.0))
        .expect("hits something");
    assert_eq!(zones[i].name, "near");
}

#[test]
fn non_convex_footprint_point_test() {
    // An L-shaped backyard: the notch is outside.
    let l = Zone {
        name: "L".into(),
        footprint: vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 10.0),
            Vec2::new(0.0, 10.0),
        ],
        y_min: 0.0,
        y_max: 100.0,
        outcome: ZoneOutcome::HomeRun,
        solid: false,
        fielders_out: false,
    };
    assert!(l.contains(Vec3::new(2.0, 1.0, 8.0)));
    assert!(l.contains(Vec3::new(8.0, 1.0, 2.0)));
    assert!(!l.contains(Vec3::new(8.0, 1.0, 8.0)), "the notch");
}

#[test]
fn a_fielder_target_inside_a_house_moves_to_the_nearest_wall() {
    let zones = vec![house()];
    // Just behind the front wall (z 40), left of centre.
    let t = keep_fielder_out(&zones, Vec3::new(-2.0, 0.0, 41.0), 1.0);
    assert!(
        (t.z - 39.0).abs() < 1e-4 && (t.x + 2.0).abs() < 1e-4,
        "{t:?}"
    );
}

#[test]
fn a_clear_target_or_an_overhead_zone_leaves_the_fielder_alone() {
    let mut roof = house();
    roof.y_min = 5.6;
    let p = Vec3::new(3.0, 0.0, 44.0);
    assert_eq!(keep_fielder_out(&[roof], p, 1.0), p, "a roof is overhead");
    let clear = Vec3::new(0.0, 0.0, 20.0);
    assert_eq!(keep_fielder_out(&[house()], clear, 1.0), clear);
}

#[test]
fn a_fenced_yard_area_keeps_fielders_out() {
    let mut yard = Zone::block(
        "yard",
        Vec3::new(0.0, 0.0, 6.0),
        Vec3::new(16.0, 1.0, 12.0),
        ZoneOutcome::InPlay,
        false,
    );
    yard.fielders_out = true;
    // The yard's centre: nearest edge is a long side (x ±8 vs z 0/12 — a
    // tie broken by edge order, so only check it ends up outside).
    let t = keep_fielder_out(std::slice::from_ref(&yard), Vec3::new(5.0, 0.0, 6.0), 0.5);
    assert!(!yard.contains(Vec3::new(t.x, 0.5, t.z)), "{t:?}");
    assert!((t.x - 8.5).abs() < 1e-4, "out the near (+X) side: {t:?}");
}
