//! `stat` 的本地统计读共用存储；`--remote` 读服务进程 management 上的 `/stat`，输出形状不随节点数变化。

use crate::service::{DeadEnd, Service, request};
use crate::support::{Frozen, PROBE_ENV, Workdir, cli, rows, until};
use kxed::serde_json::Value;
use kxed::testing::{EVENT_LIMIT, TestCluster};
use std::collections::BTreeSet;

/// `total` 里求和的键，与它在节点快照里的位置。
const SUMMED: [(&str, &str); 6] = [
    ("http_in_flight", "/http/in_flight"),
    ("connections_in_flight", "/connections/in_flight"),
    ("online_local", "/presence/online_local"),
    ("resident_instances", "/resident/instances"),
    ("resident_mailbox_depth", "/resident/mailbox_depth"),
    ("task_queue_depth", "/task/queue_depth"),
];

fn count(cell: &Value) -> u64 {
    cell.as_u64()
        .unwrap_or_else(|| panic!("not a count: {cell}"))
}

/// `--json` 是 `{nodes: [{node, stat, error}], total}`，取到快照的节点 `stat` 非 null。
fn stats(document: &Value) -> Vec<&Value> {
    document["nodes"]
        .as_array()
        .unwrap_or_else(|| panic!("no nodes array: {document}"))
        .iter()
        .map(|node| &node["stat"])
        .filter(|stat| !stat.is_null())
        .collect()
}

fn node_pids(document: &Value) -> BTreeSet<u64> {
    stats(document)
        .iter()
        .map(|stat| count(&stat["process"]["pid"]))
        .collect()
}

#[test]
fn local_stat_counts_the_shared_storage() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[(PROBE_ENV, "1")]);
    for order in 1..=3 {
        service.settle_later(order);
    }
    service.set_ledger(false);
    service.settle(4);
    service.settle(5);

    let mut stat = Value::Null;
    until("both settlements are dead", || {
        let local = cli(&work, &["stat", "--json"]);
        local.expect_code(0);
        stat = local.json();
        stat["dead_letters"] == 2
    });
    let listed = cli(&work, &["task", "list", "--json"]);
    listed.expect_code(0);
    let listed = listed.json();
    let scheduled: u64 = rows(&listed)
        .iter()
        .map(|row| count(&row["scheduled"]))
        .sum();
    assert!(scheduled >= 3, "{listed}");
    assert_eq!(
        count(&stat["tasks_scheduled"]),
        scheduled,
        "{stat}\n{listed}"
    );
    assert!(count(&stat["cron_schedules"]) >= 1, "{stat}");
    assert!(stat["cron_next_due_ms"].is_u64(), "{stat}");
    assert_eq!(stat["storage_backend"], "sqlite", "{stat}");

    let remote = cli(&work, &["stat", "--remote", "--json"]);
    remote.expect_code(0);
    let remote = remote.json();
    let pid = u64::from(service.addrs.pid);
    assert_eq!(node_pids(&remote), BTreeSet::from([pid]), "{remote}");
    assert_eq!(
        stats(&remote)[0]["plugins"]["probe"]["ready"],
        true,
        "the plugin's /stat section: {remote}"
    );
    assert_eq!(count(&remote["total"]["node_count"]), 1, "{remote}");

    // 一个节点的文本输出也是表，不是整份 JSON 文档。
    let text = cli(&work, &["stat", "--remote"]);
    text.expect_code(0);
    assert!(text.stdout.starts_with("NODE"), "{text}");
    assert!(text.stdout.contains(&pid.to_string()), "{text}");
    assert!(!text.stdout.contains("TOTAL"), "{text}");
    service.stop();
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_stat_aggregates_a_two_node_cluster_and_reports_an_unreachable_node() {
    let cluster = TestCluster::builder(env!("CARGO_BIN_EXE_kxed-smoke"))
        .nodes(2)
        .env("KXED__SERVER__MANAGEMENT__BIND", "127.0.0.1:0")
        .start()
        .await
        .expect("start cluster");
    for index in 0..2 {
        cluster
            .wait_live_nodes(index, 2, EVENT_LIMIT)
            .await
            .expect("both members are live");
    }
    let management = |index: usize| {
        cluster
            .node(index)
            .and_then(|node| node.management)
            .expect("a separate management listener")
            .to_string()
    };
    let pids: BTreeSet<u64> = (0..2)
        .map(|index| u64::from(cluster.node(index).expect("node").pid))
        .collect();
    let (a, b) = (management(0), management(1));
    let work = Workdir::create();

    // TestCluster 启动后重启过 node 0：旧 incarnation 在 gossip 失效前可能短暂使 live_nodes=3，等待双节点视图收敛到 [2]。
    let deadline = kxed::tokio::time::Instant::now() + EVENT_LIMIT;
    let both = loop {
        let out = cli(&work, &["stat", "--remote", &a, "--remote", &b, "--json"]);
        out.expect_code(0);
        let value = out.json();
        if value["total"]["fabric_live_nodes"] == kxed::serde_json::json!([2])
            || kxed::tokio::time::Instant::now() >= deadline
        {
            break value;
        }
        kxed::tokio::time::sleep(EVENT_LIMIT / 200).await;
    };
    assert_eq!(node_pids(&both), pids, "{both}");
    for stat in stats(&both) {
        assert_eq!(count(&stat["fabric"]["live_nodes"]), 2, "{both}");
    }
    let total = &both["total"];
    assert_eq!(
        total["fabric_live_nodes"],
        kxed::serde_json::json!([2]),
        "{both}"
    );
    assert_eq!(count(&total["reachable"]), 2, "{both}");
    for (key, pointer) in SUMMED {
        let nodes: u64 = stats(&both)
            .iter()
            .map(|stat| stat.pointer(pointer).and_then(Value::as_u64).unwrap_or(0))
            .sum();
        assert_eq!(count(&total[key]), nodes, "{key}: {both}");
    }
    let online_cluster: BTreeSet<u64> = stats(&both)
        .iter()
        .map(|stat| count(&stat["presence"]["online_cluster"]))
        .collect();
    assert_eq!(
        total["online_cluster"],
        kxed::serde_json::json!(online_cluster),
        "{both}"
    );

    // gossip 先于 TCP session 报出成员，session 建好之前对该成员的 ask 记 ERROR。
    until("--cluster reaches both members over Fabric", || {
        let gathered = cli(&work, &["stat", "--remote", &a, "--cluster", "--json"]);
        gathered.code == Some(0) && node_pids(&gathered.json()) == pids
    });

    // 这个地址在用例结束前一直由本用例占着：连得上，但读不到 `/stat` 的应答。
    let dead_end = DeadEnd::listen();
    let closed = dead_end.addr().to_string();
    let partial = cli(
        &work,
        &["stat", "--remote", &a, "--remote", &closed, "--json"],
    );
    partial.expect_code(69);
    let partial = partial.json();
    let reachable = cluster.node(0).expect("node 0").pid;
    assert_eq!(
        node_pids(&partial),
        BTreeSet::from([u64::from(reachable)]),
        "{partial}"
    );
    assert_eq!(count(&partial["total"]["reachable"]), 1, "{partial}");
    let unreachable = &partial["nodes"][1];
    assert_eq!(unreachable["node"], closed.as_str(), "{partial}");
    assert!(unreachable["error"].is_string(), "{partial}");

    let text = cli(&work, &["stat", "--remote", &a, "--remote", &closed]);
    text.expect_code(69);
    assert!(text.stdout.contains("ERROR: "), "{text}");
    assert!(text.stdout.contains("TOTAL"), "{text}");

    // 冻结的成员还在 membership 里但不应答：它那一行带原因，其余成员的快照照常返回，整体以 69 退出。
    let frozen = Frozen::freeze(cluster.node(1).expect("node 1").pid);
    let degraded = cli(&work, &["stat", "--remote", &a, "--cluster", "--json"]);
    drop(frozen);
    degraded.expect_code(69);
    let degraded = degraded.json();
    assert_eq!(
        node_pids(&degraded),
        BTreeSet::from([u64::from(reachable)]),
        "{degraded}"
    );
    let silent: Vec<&Value> = degraded["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["stat"].is_null())
        .collect();
    assert_eq!(silent.len(), 1, "{degraded}");
    assert!(
        silent[0]["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty()),
        "{degraded}"
    );
    assert_eq!(count(&degraded["total"]["node_count"]), 2, "{degraded}");
    assert_eq!(count(&degraded["total"]["reachable"]), 1, "{degraded}");
}

/// 同一个 management 端口上同时到达的 `?cluster=1` 请求只有一个拿到收集许可，其余得到 429；冻结一个成员拉长收集耗时。
#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_cluster_stat_requests_get_one_collection_and_one_429() {
    let cluster = TestCluster::builder(env!("CARGO_BIN_EXE_kxed-smoke"))
        .nodes(2)
        .env("KXED__SERVER__MANAGEMENT__BIND", "127.0.0.1:0")
        .start()
        .await
        .expect("start cluster");
    for index in 0..2 {
        cluster
            .wait_live_nodes(index, 2, EVENT_LIMIT)
            .await
            .expect("both members are live");
    }
    let management = cluster
        .node(0)
        .and_then(|node| node.management)
        .expect("a separate management listener");
    let _frozen = Frozen::freeze(cluster.node(1).expect("node 1").pid);

    // 一轮同时发出的请求是否重叠取决于调度，逐轮重试到某一轮里有请求被拒；每一轮都必须有一个请求拿到许可。
    let mut refused = None;
    until("a concurrent collection is refused", || {
        let answers: Vec<(u16, String)> = std::thread::scope(|scope| {
            let ask =
                || request(management, "GET", "/stat?cluster=1").expect("GET /stat?cluster=1");
            let requests: Vec<_> = (0..4).map(|_| scope.spawn(ask)).collect();
            requests
                .into_iter()
                .map(|request| request.join().expect("request thread"))
                .collect()
        });
        assert!(
            answers
                .iter()
                .all(|(status, _)| matches!(status, 200 | 429)),
            "{answers:?}"
        );
        assert!(
            answers.iter().any(|(status, _)| *status == 200),
            "{answers:?}"
        );
        refused = answers.into_iter().find(|(status, _)| *status == 429);
        refused.is_some()
    });
    let (_, body) = refused.expect("a refused answer");
    assert!(
        body.contains("another cluster stat collection is in progress"),
        "{body}"
    );
}
