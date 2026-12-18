use super::*;

fn road() -> Road {
    Road {
        z: 26.0,
        half_width: 4.0,
        half_length: 120.0,
        speed: 9.0,
        mean_gap_secs: 30.0,
        stun_secs: 4.0,
    }
}

#[test]
fn cars_come_between_half_and_one_and_a_half_mean_gaps() {
    let road = road();
    for salt in [0.0, 1.7, 42.0, 913.25] {
        let traffic = Traffic { salt, ..default() };
        for n in 0..50 {
            let gap = traffic.gap(&road, n);
            assert!((15.0..=45.0).contains(&gap), "salt {salt} car {n}: {gap}");
        }
    }
}

#[test]
fn the_same_salt_sends_the_same_cars() {
    let road = road();
    let a = Traffic {
        salt: 3.25,
        ..default()
    };
    let b = a.clone();
    for n in 0..10 {
        assert_eq!(a.gap(&road, n), b.gap(&road, n));
        assert_eq!(a.dir(n), b.dir(n));
    }
}

#[test]
fn cars_take_turns_driving_each_way() {
    let traffic = Traffic {
        salt: 7.0,
        ..default()
    };
    for n in 0..10 {
        assert_eq!(traffic.dir(n), -traffic.dir(n + 1));
    }
}

#[test]
fn a_car_hits_a_fielder_in_its_lane_and_misses_one_on_the_curb() {
    let car = Vec3::new(0.0, 0.0, 24.0);
    assert!(car_hits(car, Vec3::new(1.5, 0.0, 24.8)));
    assert!(car_hits(car, Vec3::new(-2.4, 0.0, 23.0)));
    assert!(!car_hits(car, Vec3::new(0.0, 0.0, 21.0)));
    assert!(!car_hits(car, Vec3::new(4.0, 0.0, 24.0)));
}
