use super::*;

#[test]
fn ragdoll_parts_meet_only_the_ground_and_props() {
    let filter = ragdoll_filter();
    for other in [BALL_GROUP, PLAYER_GROUP, CAR_GROUP, RAGDOLL_GROUP] {
        assert!((filter & other).is_empty(), "{other:?} should pass through");
    }
    // The ground and the props keep the default (all) membership.
    assert!(!(filter & Group::ALL).is_empty());
}

#[test]
fn every_joint_anchor_sits_where_its_part_hangs() {
    let parts = parts();
    let torso = parts[0].centre;
    for (i, part) in parts.iter().enumerate().skip(1) {
        let (on_torso, on_part) = part.joint.expect("every limb hangs off the torso");
        let gap = (torso + on_torso).distance(part.centre + on_part);
        assert!(gap < 0.06, "part {i}: anchors {gap} m apart");
    }
}
