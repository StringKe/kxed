use super::validate;
use serde_yaml_ng::Value;

fn deployment(name: &str, replicas: i64, surge: i64, unavailable: i64, quorum: i64) -> Value {
    serde_yaml_ng::from_str(&format!(
        "metadata:\n  name: {name}\nspec:\n  replicas: {replicas}\n  strategy:\n    type: RollingUpdate\n    rollingUpdate:\n      maxSurge: {surge}\n      maxUnavailable: {unavailable}\n  template:\n    spec:\n      containers:\n        - env:\n            - name: KXED__FABRIC__PLACEMENT__QUORUM\n              value: \"{quorum}\"\n"
    ))
    .expect("fixture is valid YAML")
}

fn check(deployments: &[Value]) -> Result<(), String> {
    let borrowed: Vec<&Value> = deployments.iter().collect();
    validate(&borrowed, "fixture").map_err(|error| error.to_string())
}

#[test]
fn surging_both_split_workloads_can_form_two_disjoint_quorums() {
    let surging = [
        deployment("kxed-public", 2, 1, 0, 3),
        deployment("kxed-background", 2, 1, 0, 3),
    ];
    let error = check(&surging).expect_err("six live nodes cannot be covered by a quorum of three");
    assert!(error.contains("allows 6 live nodes"), "{error}");

    let bounded = [
        deployment("kxed-public", 2, 1, 0, 3),
        deployment("kxed-background", 2, 0, 1, 3),
    ];
    check(&bounded).expect("one surge and one shrink keep the quorum a strict majority");
}

#[test]
fn one_workload_rolling_must_not_drop_the_cluster_below_quorum() {
    let thin = [
        deployment("kxed-public", 2, 0, 2, 3),
        deployment("kxed-background", 2, 1, 0, 3),
    ];
    let error = check(&thin).expect_err("losing two of four nodes breaks a quorum of three");
    assert!(error.contains("drops to 2 live nodes"), "{error}");
}

#[test]
fn concurrent_rollouts_must_not_drop_the_cluster_below_quorum() {
    let both_shrink = [
        deployment("kxed-public", 2, 0, 1, 3),
        deployment("kxed-background", 2, 0, 1, 3),
    ];
    let error = check(&both_shrink)
        .expect_err("one apply rolls both workloads and loses two of four nodes");
    assert!(error.contains("drops to 2 live nodes"), "{error}");
}

#[test]
fn every_workload_in_one_overlay_shares_a_quorum() {
    let split = [
        deployment("kxed-public", 2, 0, 1, 3),
        deployment("kxed-background", 2, 0, 1, 2),
    ];
    let error = check(&split).expect_err("mismatched quorums cannot both be a majority");
    assert!(error.contains("same placement quorum"), "{error}");
}

#[test]
fn a_single_node_rollback_still_refuses_to_run_two_owners() {
    let surging = [deployment("kxed", 1, 1, 0, 1)];
    let error = check(&surging).expect_err("a surging seedless rollback runs two isolated owners");
    assert!(error.contains("allows 2 live nodes"), "{error}");

    check(&[deployment("kxed", 1, 0, 1, 1)]).expect("a shrink-only rollback keeps one owner");
}

#[test]
fn a_rollout_that_cannot_progress_is_rejected() {
    let stuck = [deployment("kxed", 2, 0, 0, 2)];
    let error = check(&stuck).expect_err("no surge and no unavailable Pod never rolls");
    assert!(error.contains("cannot make rollout progress"), "{error}");
}
