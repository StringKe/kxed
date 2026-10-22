use super::super::builtin::BuiltinOutcome;
use super::super::exit;
use crate::protocol::http::stat::NodeStat;
use crate::AppErr;
use kxed_core::command::{Cell, Output, Table};
use serde_json::{json, Value};

const COLUMNS: [&str; 12] = [
    "node",
    "pid",
    "version",
    "uptime_secs",
    "http_in_flight",
    "connections_in_flight",
    "online_local",
    "online_cluster",
    "resident_instances",
    "resident_mailbox_depth",
    "task_queue_depth",
    "fabric_live_nodes",
];

pub(super) type Node = (String, Result<NodeStat, String>);

/// 输出形状不随节点数变化：文本是每节点一行的表（多于一个节点时末行 TOTAL），`--json` 是 `{nodes, total}`，
/// 完整快照（含 plugin 段落）在 `nodes[].stat` 里。有节点取不到快照时整体退出 69，其余节点照常输出。
pub(super) fn outcome(nodes: Vec<Node>, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let reached: Vec<&NodeStat> = nodes
        .iter()
        .filter_map(|(_, stat)| stat.as_ref().ok())
        .collect();
    let code = if reached.len() == nodes.len() {
        exit::SUCCESS
    } else {
        exit::UNAVAILABLE
    };
    let output = if json {
        Output::Value(document(&nodes, &reached)?)
    } else {
        table(&nodes, &reached).into()
    };
    Ok(BuiltinOutcome::with_code(output, code))
}

fn table(nodes: &[Node], reached: &[&NodeStat]) -> Table {
    let mut table = Table::new(COLUMNS).empty("No nodes.");
    for (node, stat) in nodes {
        match stat {
            Ok(stat) => table.push(row(node, stat)),
            Err(error) => table.push(error_row(node, error)),
        };
    }
    if nodes.len() > 1 {
        table.push(total_row(reached));
    }
    table
}

fn row(node: &str, stat: &NodeStat) -> Vec<Cell> {
    vec![
        Cell::from(node),
        Cell::from(stat.process.pid),
        Cell::from(&stat.process.app_version),
        Cell::from(stat.process.uptime_secs),
        Cell::from(stat.http.in_flight),
        Cell::from(stat.connections.in_flight),
        Cell::from(stat.presence.online_local),
        Cell::from(stat.presence.online_cluster),
        Cell::from(resident_instances(stat)),
        Cell::from(resident_mailbox_depth(stat)),
        Cell::from(stat.task.queue_depth),
        Cell::from(stat.fabric.live_nodes),
    ]
}

/// 原因只在 NODE 之后写一次，其余列留空。
fn error_row(node: &str, error: &str) -> Vec<Cell> {
    let mut row = vec![Cell::from(node), Cell::from(format!("ERROR: {error}"))];
    row.resize(COLUMNS.len(), Cell::Null);
    row
}

fn resident_instances(stat: &NodeStat) -> u64 {
    stat.resident
        .as_ref()
        .map_or(0, |resident| resident.instances)
}

fn resident_mailbox_depth(stat: &NodeStat) -> u64 {
    stat.resident
        .as_ref()
        .map_or(0, |resident| resident.mailbox_depth)
}

/// 数值来自远端节点，不可信：饱和相加，伪造的大数只会停在 `u64::MAX`，不会让命令 panic 或回绕。
fn sum(stats: &[&NodeStat], field: fn(&NodeStat) -> u64) -> u64 {
    stats
        .iter()
        .fold(0, |total, stat| total.saturating_add(field(stat)))
}

/// 各节点各自的集群视图，去重后升序；多于一个值说明视图不一致，可能是分区或成员尚未收敛。
fn views(stats: &[&NodeStat], field: fn(&NodeStat) -> u64) -> Vec<u64> {
    let mut values: Vec<u64> = stats.iter().map(|stat| field(stat)).collect();
    values.sort_unstable();
    values.dedup();
    values
}

fn versions<'a>(stats: &[&'a NodeStat]) -> Vec<&'a str> {
    let mut values: Vec<&str> = stats
        .iter()
        .map(|stat| stat.process.app_version.as_str())
        .collect();
    values.sort_unstable();
    values.dedup();
    values
}

/// 进程内指标求和；在线总数与成员数只核对是否一致，不一致时写成 `min..max!`。
fn total_row(stats: &[&NodeStat]) -> Vec<Cell> {
    let agreed = |values: Vec<u64>| match (values.first(), values.last()) {
        (Some(min), Some(max)) if min == max => Cell::from(*min),
        (Some(min), Some(max)) => Cell::from(format!("{min}..{max}!")),
        _ => Cell::Null,
    };
    let version = match versions(stats).as_slice() {
        [] => Cell::Null,
        [only] => Cell::from(*only),
        many => Cell::from(format!("{}!", many.join(", "))),
    };
    vec![
        Cell::from("TOTAL"),
        Cell::Null,
        version,
        Cell::Null,
        Cell::from(sum(stats, |stat| stat.http.in_flight)),
        Cell::from(sum(stats, |stat| stat.connections.in_flight)),
        Cell::from(sum(stats, |stat| stat.presence.online_local)),
        agreed(views(stats, |stat| stat.presence.online_cluster)),
        Cell::from(sum(stats, resident_instances)),
        Cell::from(sum(stats, resident_mailbox_depth)),
        Cell::from(sum(stats, |stat| stat.task.queue_depth)),
        agreed(views(stats, |stat| stat.fabric.live_nodes)),
    ]
}

/// `nodes[]` 的 `stat` 与 `error` 恰有一个非 null；`total` 的集群视图是各节点取值去重后的数组。
fn document(nodes: &[Node], reached: &[&NodeStat]) -> Result<Value, AppErr> {
    let nodes = nodes
        .iter()
        .map(|(node, stat)| {
            Ok(match stat {
                Ok(stat) => {
                    let stat = serde_json::to_value(stat).map_err(exit::failure)?;
                    json!({ "node": node, "stat": stat, "error": null })
                }
                Err(error) => json!({ "node": node, "stat": null, "error": error }),
            })
        })
        .collect::<Result<Vec<Value>, AppErr>>()?;
    Ok(json!({
        "total": {
            "node_count": nodes.len(),
            "reachable": reached.len(),
            "versions": versions(reached),
            "http_in_flight": sum(reached, |stat| stat.http.in_flight),
            "connections_in_flight": sum(reached, |stat| stat.connections.in_flight),
            "online_local": sum(reached, |stat| stat.presence.online_local),
            "online_cluster": views(reached, |stat| stat.presence.online_cluster),
            "resident_instances": sum(reached, resident_instances),
            "resident_mailbox_depth": sum(reached, resident_mailbox_depth),
            "task_queue_depth": sum(reached, |stat| stat.task.queue_depth),
            "fabric_live_nodes": views(reached, |stat| stat.fabric.live_nodes),
        },
        "nodes": nodes,
    }))
}
