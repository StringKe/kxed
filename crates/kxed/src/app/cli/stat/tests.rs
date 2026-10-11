use super::aggregate::outcome;
use crate::protocol::http::stat::{
    ConnectionsStat, FabricStat, HttpStat, LogStat, NodeStat, PresenceStat, ProcessStat, TaskStat,
};
use kxed_core::command::{Cell, Output, Table};
use serde_json::json;

fn node(in_flight: u64, cluster_online: u64, live_nodes: u64) -> NodeStat {
    NodeStat {
        node: "0".repeat(32),
        process: ProcessStat {
            pid: 7,
            app_version: "1.0.0".to_owned(),
            kxed_version: "0.1.0".to_owned(),
            build_generation: 0,
            uptime_s: 3,
            environment: "production".to_owned(),
            capabilities: Vec::new(),
        },
        http: HttpStat {
            in_flight,
            responses_by_class: Default::default(),
        },
        connections: ConnectionsStat { open: 2, limit: 10 },
        presence: PresenceStat {
            local_online: 1,
            cluster_online,
        },
        resident: None,
        fabric: FabricStat {
            cluster_id: "kxed".to_owned(),
            live_nodes,
        },
        task: TaskStat { queue_depth: 4 },
        log: LogStat {
            dropped_lines: None,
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
    assert_eq!(column(&table, total, "conn_open"), Cell::Uint(4));
    assert_eq!(column(&table, total, "task_queue"), Cell::Uint(8));
    assert_eq!(column(&table, total, "online_cluster"), Cell::Uint(5));
    assert_eq!(column(&table, total, "fabric_live"), Cell::Uint(2));
    assert_eq!(column(&table, total, "version"), Cell::from("1.0.0"));
    assert_eq!(column(&table, total, "residents"), Cell::Uint(0));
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
    assert_eq!(column(&table, total, "fabric_live"), Cell::from("1..2!"));
    assert_eq!(column(&table, total, "online_cluster"), Cell::from("4..5!"));
    let (_, document) = document(nodes());
    assert_eq!(document["total"]["fabric_live"], json!([1, 2]));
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
    assert_eq!(document["total"]["nodes"], 2);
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

#[test]
fn a_single_unreachable_node_is_an_error_row() {
    let (code, table) = table(vec![("a:1".to_owned(), Err("cannot connect".to_owned()))]);
    assert_eq!(code, 69);
    assert_eq!(table.rows().len(), 1);
}
