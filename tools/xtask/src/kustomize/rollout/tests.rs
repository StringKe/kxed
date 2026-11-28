use super::validate;
use serde_json::json;
use serde_norway::Value;

fn deployment(name: &str, replicas: i64, surge: i64, unavailable: i64, quorum: i64) -> Value {
    serde_norway::from_str(&format!(
        "metadata:\n  name: {name}\nspec:\n  replicas: {replicas}\n  strategy:\n    type: RollingUpdate\n    rollingUpdate:\n      maxSurge: {surge}\n      maxUnavailable: {unavailable}\n  template:\n    metadata:\n      labels:\n        app.kubernetes.io/name: kxed-example-full-backend\n        app.kubernetes.io/component: {name}\n    spec:\n      containers:\n        - env:\n            - name: KXED__FABRIC__PLACEMENT__QUORUM\n              value: \"{quorum}\"\n"
    ))
    .expect("fixture is valid YAML")
}

fn with_expected(mut deployment: Value, expected: i64) -> Value {
    let env = deployment["spec"]["template"]["spec"]["containers"][0]["env"]
        .as_sequence_mut()
        .unwrap();
    env.push(
        serde_norway::to_value(json!({"name": "KXED__FABRIC__PLACEMENT__EXPECTED_NODES", "value": expected.to_string()}))
            .unwrap(),
    );
    deployment
}

fn with_spread(mut deployment: Value, constraint: serde_json::Value) -> Value {
    deployment["spec"]["template"]["spec"]["topologySpreadConstraints"] =
        serde_norway::to_value(json!([constraint])).unwrap();
    deployment
}

fn hostname_spread(component: &str) -> serde_json::Value {
    json!({
        "maxSkew": 1,
        "topologyKey": "kubernetes.io/hostname",
        "whenUnsatisfiable": "DoNotSchedule",
        "labelSelector": {"matchLabels": {"app.kubernetes.io/name": "kxed-example-full-backend", "app.kubernetes.io/component": component}},
        "matchLabelKeys": ["pod-template-hash"]
    })
}

fn raw(deployments: &[Value]) -> Result<(), String> {
    let borrowed: Vec<&Value> = deployments.iter().collect();
    validate(&borrowed, "fixture").map_err(|error| error.to_string())
}

/// 补齐 expected_nodes 与 hostname 分散约束，让用例只检验各自关心的滚动不变量。
fn check(deployments: &[Value]) -> Result<(), String> {
    let steady: i64 = deployments
        .iter()
        .map(|deployment| deployment["spec"]["replicas"].as_i64().unwrap())
        .sum();
    let complete: Vec<Value> = deployments
        .iter()
        .map(|deployment| {
            let name = deployment["metadata"]["name"].as_str().unwrap().to_owned();
            with_spread(
                with_expected(deployment.clone(), steady),
                hostname_spread(&name),
            )
        })
        .collect();
    raw(&complete)
}

#[test]
fn rollout_arithmetic_overflow_is_rejected() {
    let complete = |name: &str, replicas, surge, unavailable, quorum, expected| {
        with_spread(
            with_expected(
                deployment(name, replicas, surge, unavailable, quorum),
                expected,
            ),
            hostname_spread(name),
        )
    };
    let cases = [
        (
            vec![complete("kxed", 1, 0, 1, i64::MAX, 1)],
            "placement quorum doubled",
        ),
        (
            vec![complete("kxed", 1, i64::MAX, 1, 1, 1)],
            "rollout progress Pod count",
        ),
        (
            vec![complete("kxed", 1, i64::MAX, 0, 1, 1)],
            "rollout peak node count",
        ),
        (
            vec![
                complete("first", i64::MAX, 0, 1, 1, 1),
                complete("second", 1, 0, 1, 1, 1),
            ],
            "steady replica count",
        ),
    ];
    for (deployments, label) in cases {
        let error = raw(&deployments).unwrap_err();
        assert!(
            error.contains(label) && error.contains("exceeds i64 range"),
            "{error}"
        );
    }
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

/// expected_nodes 是启动期多数派校验的唯一规模来源，必须等于 overlay 的稳态副本总数。
#[test]
fn expected_nodes_equals_the_steady_replica_count() {
    let spread = |deployment: Value| {
        let name = deployment["metadata"]["name"].as_str().unwrap().to_owned();
        with_spread(deployment, hostname_spread(&name))
    };
    let missing = [spread(deployment("kxed", 3, 0, 1, 2))];
    let error =
        raw(&missing).expect_err("a workload without expected_nodes skips the startup check");
    assert!(error.contains("EXPECTED_NODES"), "{error}");

    let partial = [
        spread(with_expected(deployment("kxed-public", 2, 1, 0, 3), 2)),
        spread(with_expected(deployment("kxed-background", 2, 0, 1, 3), 2)),
    ];
    let error = raw(&partial).expect_err("each split workload must count the whole mesh");
    assert!(error.contains("4 steady-state replicas"), "{error}");

    let minority = [deployment("kxed", 4, 0, 1, 2)];
    let error = check(&minority).expect_err("two of four is not a strict majority");
    assert!(error.contains("strict majority"), "{error}");
}

#[test]
fn replicated_workloads_spread_across_nodes() {
    let base = || with_expected(deployment("kxed", 3, 0, 1, 2), 3);
    raw(&[with_spread(base(), hostname_spread("kxed"))])
        .expect("hostname spread selecting its own Pods");

    let mut soft = hostname_spread("kxed");
    soft["whenUnsatisfiable"] = json!("ScheduleAnyway");
    let mut foreign = hostname_spread("kxed");
    foreign["labelSelector"]["matchLabels"]["app.kubernetes.io/component"] = json!("other");
    let mut zone_only = hostname_spread("kxed");
    zone_only["topologyKey"] = json!("topology.kubernetes.io/zone");
    for (case, deployment) in [
        ("missing", base()),
        ("ScheduleAnyway", with_spread(base(), soft)),
        ("foreign selector", with_spread(base(), foreign)),
        ("zone only", with_spread(base(), zone_only)),
    ] {
        let error = raw(&[deployment]).expect_err(case);
        assert!(error.contains("kubernetes.io/hostname"), "{case}: {error}");
    }

    raw(&[with_expected(deployment("kxed", 1, 0, 1, 1), 1)])
        .expect("a single replica has nothing to spread");
}

/// 只写 seeds 与 EXPECTED_NODES 时按 `expected / 2 + 1` 推出 quorum，滚动不变量按推出值检验。
fn seeded(name: &str, replicas: i64, surge: i64, unavailable: i64) -> Value {
    serde_norway::from_str(&format!(
        "metadata:\n  name: {name}\nspec:\n  replicas: {replicas}\n  strategy:\n    type: RollingUpdate\n    rollingUpdate:\n      maxSurge: {surge}\n      maxUnavailable: {unavailable}\n  template:\n    metadata:\n      labels:\n        app.kubernetes.io/name: kxed-example-full-backend\n        app.kubernetes.io/component: {name}\n    spec:\n      containers:\n        - env:\n            - name: KXED__FABRIC__SEEDS\n              value: kxed-mesh:7901\n"
    ))
    .expect("fixture is valid YAML")
}

#[test]
fn a_seeded_overlay_derives_its_quorum_from_expected_nodes() {
    check(&[seeded("kxed", 3, 0, 1)]).expect("three replicas derive a quorum of two");
    let split = [
        seeded("kxed-public", 2, 0, 1),
        seeded("kxed-background", 2, 1, 0),
    ];
    check(&split).expect("four replicas derive a quorum of three");
    let error = check(&[
        seeded("kxed-public", 2, 0, 1),
        seeded("kxed-background", 2, 0, 1),
    ])
    .expect_err("rolling both workloads drops below the derived quorum of three");
    assert!(error.contains("below the placement quorum of 3"), "{error}");
    let error = raw(&[with_spread(
        seeded("kxed", 3, 0, 1),
        hostname_spread("kxed"),
    )])
    .expect_err("seeds without a size or an explicit quorum cannot derive a majority");
    assert!(error.contains("EXPECTED_NODES is required"), "{error}");
    let explicit = with_expected(deployment("kxed", 4, 0, 1, 2), 4);
    let error = raw(&[with_spread(explicit, hostname_spread("kxed"))])
        .expect_err("an explicit quorum still has to be a strict majority");
    assert!(error.contains("strict majority"), "{error}");
}
