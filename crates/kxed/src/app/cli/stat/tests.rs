use super::aggregate::outcome;
use super::cluster::nodes_of;
use super::local::{bounded, cron_run_name, report, section, SectionError};
use crate::protocol::http::stat::{
    ClusterNode, ClusterStat, ConnectionsStat, FabricStat, HttpStat, LogStat, NodeStat,
    PresenceStat, ProcessStat, TaskStat,
};
use kxed_core::command::{Cell, Output, Record, Table};
use kxed_core::testing::UNTESTED_DEADLINE;
use serde_json::json;
use std::time::Duration;

fn node(in_flight: u64, online_cluster: u64, live_nodes: u64) -> NodeStat {
    NodeStat {
        node: "0".repeat(32),
        process: ProcessStat {
            pid: 7,
            app_version: "1.0.0".to_owned(),
            kxed_version: "0.0.1-alpha".to_owned(),
            build_generation: 0,
            uptime_secs: 3,
            environment: "production".to_owned(),
            capabilities: Vec::new(),
        },
        http: HttpStat {
            in_flight,
            responses_by_class: Default::default(),
        },
        connections: ConnectionsStat {
            in_flight: 2,
            limit: 10,
        },
        presence: PresenceStat {
            online_local: 1,
            online_cluster,
        },
        resident: None,
        fabric: FabricStat {
            cluster_id: "kxed".to_owned(),
            live_nodes,
        },
        task: TaskStat { queue_depth: 4 },
        log: LogStat {
            line_drop_total: None,
        },
        plugins: Default::default(),
    }
}

fn table(nodes: Vec<(String, Result<NodeStat, String>)>) -> (u8, Table) {
    let result = outcome(nodes, false).unwrap();
    match result.output {
        Output::Table(table) => (result.code, table),
        other => panic!("stat renders a table, got {other:?}"),
    }
}

fn document(nodes: Vec<(String, Result<NodeStat, String>)>) -> (u8, serde_json::Value) {
    let result = outcome(nodes, true).unwrap();
    (result.code, result.output.to_json())
}

fn column(table: &Table, row: &[Cell], name: &str) -> Cell {
    let index = table
        .columns()
        .iter()
        .position(|column| *column == name)
        .expect("column");
    row[index].clone()
}

#[test]
fn the_total_row_sums_process_counters_and_keeps_agreeing_cluster_views() {
    let (code, table) = table(vec![
        ("10.0.0.1:9090".to_owned(), Ok(node(3, 5, 2))),
        ("10.0.0.2:9090".to_owned(), Ok(node(4, 5, 2))),
    ]);
    assert_eq!(code, 0);
    assert_eq!(table.rows().len(), 3);
    let total = &table.rows()[2];
    assert_eq!(column(&table, total, "node"), Cell::from("TOTAL"));
    assert_eq!(column(&table, total, "http_in_flight"), Cell::Uint(7));
    assert_eq!(
        column(&table, total, "connections_in_flight"),
        Cell::Uint(4)
    );
    assert_eq!(column(&table, total, "task_queue_depth"), Cell::Uint(8));
    assert_eq!(column(&table, total, "online_cluster"), Cell::Uint(5));
    assert_eq!(column(&table, total, "fabric_live_nodes"), Cell::Uint(2));
    assert_eq!(column(&table, total, "version"), Cell::from("1.0.0"));
    assert_eq!(column(&table, total, "resident_instances"), Cell::Uint(0));
}

#[test]
fn disagreeing_cluster_views_are_marked_instead_of_summed() {
    let nodes = || {
        vec![
            ("a:1".to_owned(), Ok(node(0, 5, 2))),
            ("b:1".to_owned(), Ok(node(0, 4, 1))),
        ]
    };
    let (_, table) = table(nodes());
    let total = &table.rows()[2];
    assert_eq!(
        column(&table, total, "fabric_live_nodes"),
        Cell::from("1..2!")
    );
    assert_eq!(column(&table, total, "online_cluster"), Cell::from("4..5!"));
    let (_, document) = document(nodes());
    assert_eq!(document["total"]["fabric_live_nodes"], json!([1, 2]));
    assert_eq!(document["total"]["online_cluster"], json!([4, 5]));
}

#[test]
fn an_unreachable_node_keeps_its_reason_and_exits_unavailable() {
    let nodes = || {
        vec![
            ("a:1".to_owned(), Ok(node(1, 1, 1))),
            ("b:1".to_owned(), Err("cannot connect".to_owned())),
        ]
    };
    let (code, table) = table(nodes());
    assert_eq!(code, 69);
    let failed = &table.rows()[1];
    assert_eq!(column(&table, failed, "node"), Cell::from("b:1"));
    assert_eq!(
        column(&table, failed, "pid"),
        Cell::from("ERROR: cannot connect")
    );
    assert_eq!(column(&table, failed, "version"), Cell::Null);
    let total = &table.rows()[2];
    assert_eq!(column(&table, total, "http_in_flight"), Cell::Uint(1));

    let (code, document) = document(nodes());
    assert_eq!(code, 69);
    assert_eq!(document["nodes"][1]["error"], "cannot connect");
    assert_eq!(document["nodes"][1]["stat"], json!(null));
    assert_eq!(document["total"]["node_count"], 2);
    assert_eq!(document["total"]["reachable"], 1);
}

/// 节点数不改变形状：一个节点也是一行的表，JSON 也是 `{nodes, total}`，完整快照在 `nodes[0].stat`。
#[test]
fn a_single_node_has_the_same_shape_as_many() {
    let (code, table) = table(vec![("a:1".to_owned(), Ok(node(1, 1, 1)))]);
    assert_eq!(code, 0);
    assert_eq!(table.rows().len(), 1);
    assert_eq!(column(&table, &table.rows()[0], "pid"), Cell::Uint(7));

    let (code, document) = document(vec![("a:1".to_owned(), Ok(node(1, 1, 1)))]);
    assert_eq!(code, 0);
    let stat = &document["nodes"][0]["stat"];
    assert_eq!(stat["process"]["pid"], 7);
    assert!(stat["plugins"].is_object(), "{document}");
    assert_eq!(document["nodes"][0]["error"], json!(null));
    assert_eq!(document["total"]["http_in_flight"], 1);
    assert_eq!(document["total"]["versions"], json!(["1.0.0"]));
}

/// 远端节点的数值不可信：伪造的大数让合计停在上限，不回绕也不 panic。
#[test]
fn hostile_counters_saturate_instead_of_overflowing() {
    let nodes = || {
        vec![
            ("a:1".to_owned(), Ok(node(u64::MAX, 1, 1))),
            ("b:1".to_owned(), Ok(node(7, 1, 1))),
        ]
    };
    let (_, table) = table(nodes());
    let total = &table.rows()[2];
    assert_eq!(
        column(&table, total, "http_in_flight"),
        Cell::Uint(u64::MAX)
    );
    let (_, document) = document(nodes());
    assert_eq!(document["total"]["http_in_flight"], json!(u64::MAX));
}

/// 成员既没有快照也没有原因时仍算没取到，整体退出 69。
#[test]
fn a_cluster_member_without_a_snapshot_is_an_error_row() {
    let cluster = ClusterStat {
        collected_by: "a".to_owned(),
        nodes: vec![
            ClusterNode {
                node: "a".to_owned(),
                stat: Some(node(1, 2, 2)),
                error: None,
            },
            ClusterNode {
                node: "b".to_owned(),
                stat: None,
                error: Some("Timeout".to_owned()),
            },
            ClusterNode {
                node: "c".to_owned(),
                stat: None,
                error: None,
            },
        ],
    };
    let (code, document) = document(nodes_of(cluster));
    assert_eq!(code, 69);
    assert_eq!(document["total"]["reachable"], 1);
    assert_eq!(document["nodes"][1]["error"], "Timeout");
    assert_eq!(document["nodes"][2]["error"], "no snapshot");
    assert_eq!(document["nodes"][0]["stat"]["process"]["pid"], 7);
}

/// `cron_next_schedule` 的值能原样交给 `cron run`：有名计划写 `<task>/<name>`，无名计划写计划 id。
#[test]
fn the_next_schedule_is_written_the_way_cron_run_accepts_it() {
    assert_eq!(
        cron_run_name("Settle", Some("nightly"), &"00ff"),
        "Settle/nightly"
    );
    assert_eq!(cron_run_name("Settle", None, &"00ff"), "00ff");
}

/// 普查超时与存储故障分开说：超时点出要调的键，故障带上原因；失败的段没有值。
#[test]
fn a_failed_section_names_its_cause() {
    let mut failures = Vec::new();
    let read: Option<u64> = section(&mut failures, "redis", "backlog", Ok::<_, String>(3));
    assert_eq!(read, Some(3));
    let timed_out: Option<u64> = section(
        &mut failures,
        "redis",
        "backlog",
        Err(kxed_runtime::task::TaskControlError::Timeout),
    );
    let failed: Option<u64> = section(
        &mut failures,
        "redis",
        "Cron schedules",
        Err("connection refused".to_owned()),
    );
    assert_eq!((timed_out, failed), (None, None));
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("backlog") && failures[0].contains("tasks.storage.startup_timeout"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("Cron schedules") && failures[1].contains("connection refused"),
        "{failures:?}"
    );
}

/// Cron 一段逐页翻，整体期限到了就是超时：与积压、死信两段同一种说法，点出同一个键。
#[tokio::test]
async fn a_section_that_outlives_its_deadline_is_a_timeout_not_a_storage_failure() {
    let never = std::future::pending::<Result<u64, String>>();
    let slow = bounded(Duration::from_millis(1), never).await;
    assert_eq!(slow, Err(SectionError::Timeout));
    let refused = async { Err::<u64, _>("connection refused".to_owned()) };
    assert_eq!(
        bounded(UNTESTED_DEADLINE, refused).await,
        Err(SectionError::Failed("connection refused".to_owned()))
    );
    assert_eq!(bounded(UNTESTED_DEADLINE, async { Ok(3_u64) }).await, Ok(3));

    let mut failures = Vec::new();
    assert_eq!(
        section(&mut failures, "sqlite", "Cron schedules", slow),
        None
    );
    assert!(
        failures[0].contains("Cron schedules")
            && failures[0].contains("tasks.storage.startup_timeout"),
        "{failures:?}"
    );
}

/// 失败段的原因跟着结果走：文本模式是 note，`--json` 是 `errors` 数组；没有失败时 `errors` 是空数组。
#[test]
fn a_partial_local_stat_carries_its_causes_in_the_result() {
    let record = || Record::new().field("dead_letters", Cell::Null);
    let failures = || vec!["reading dead letters failed: connection refused".to_owned()];

    let text = report(record(), failures(), false);
    assert!(text.is_failed());
    match text.body() {
        Output::Record(record) => assert_eq!(record.notes(), failures()),
        other => panic!("text mode renders a record, got {other:?}"),
    }
    let document = report(record(), failures(), true);
    assert!(document.is_failed());
    assert_eq!(
        document.to_json(),
        json!({"dead_letters": null, "errors": failures()})
    );

    let whole = report(record(), Vec::new(), true);
    assert!(!whole.is_failed());
    assert_eq!(whole.to_json()["errors"], json!([]));
}

#[test]
fn a_single_unreachable_node_is_an_error_row() {
    let (code, table) = table(vec![("a:1".to_owned(), Err("cannot connect".to_owned()))]);
    assert_eq!(code, 69);
    assert_eq!(table.rows().len(), 1);
}
