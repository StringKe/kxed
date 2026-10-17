//! `stat`：不带 `--remote` 时以命令进程读 Task 存储的统计；带 `--remote` 时不启动 plugin，
//! 向运行中进程的 management `GET /stat` 取进程内快照，多个节点汇总成一张表。

mod aggregate;
mod cluster;
mod local;
mod remote;
#[cfg(test)]
mod tests;

use super::builtin::{Builtin, BuiltinFuture, BuiltinOutcome};
use crate::app::App;
use crate::AppErr;
use kxed_core::command::{usage_error, ArgKind, ArgSpec, CommandTier, ParsedArgs};

const REMOTE: &str = "remote";
const CLUSTER: &str = "cluster";

pub(crate) const STAT: Builtin = Builtin {
    path: &["stat"],
    about: "Show Task storage statistics; with --remote, show the connection, request, Resident and Fabric snapshot of running processes",
    args: &[
        ArgSpec {
            name: REMOTE,
            kind: ArgKind::Value,
            long: Some(REMOTE),
            short: None,
            help: "Management address of a running process, repeatable; every IP a host name resolves to is queried. Without a value, uses this machine's server.addr_file or server.management.bind",
            value_name: Some("HOST:PORT"),
            required: false,
            multiple: true,
            default: None,
            conflicts_with: &[],
            requires: &[],
            required_unless: &[],
            validate: None,
        },
        ArgSpec {
            name: CLUSTER,
            kind: ArgKind::Flag,
            long: Some(CLUSTER),
            short: None,
            help: "Ask the one node given by --remote to collect the snapshot of every cluster member",
            value_name: None,
            required: false,
            multiple: false,
            default: None,
            conflicts_with: &[],
            requires: &[REMOTE],
            required_unless: &[],
            validate: None,
        },
    ],
    optional_values: &[REMOTE],
    tier: CommandTier::Offline,
    run,
};

/// fuzz 入口：字节按远端 `/stat` 的单节点快照与 `?cluster=1` 的收集结果两种形状解码（Fabric 应答是前一种），
/// 解出的再走文本与 JSON 两条汇总路径。返回是否解出；汇总 panic 或报错即为缺陷。
#[cfg(feature = "fuzz")]
pub(crate) fn decode_and_aggregate(body: &[u8]) -> bool {
    use crate::protocol::http::stat::{ClusterStat, NodeStat};
    let mut decoded = Vec::new();
    if let Ok(stat) = serde_json::from_slice::<NodeStat>(body) {
        let peer = ("peer".to_owned(), Ok(stat.clone()));
        decoded.push(vec![("node".to_owned(), Ok(stat)), peer]);
    }
    if let Ok(cluster) = serde_json::from_slice::<ClusterStat>(body) {
        decoded.push(cluster::nodes_of(cluster));
    }
    for nodes in &decoded {
        for json in [false, true] {
            let outcome = aggregate::outcome(nodes.clone(), json);
            assert!(outcome.is_ok(), "aggregating decoded snapshots failed");
        }
    }
    !decoded.is_empty()
}

fn run(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(stat(app, args))
}

async fn stat(app: App, args: ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let remote = args.raw(REMOTE);
    let json = args.has_flag("json");
    if remote.is_empty() {
        return local::stat(app, json).await;
    }
    let local = remote
        .iter()
        .any(String::is_empty)
        .then(|| remote::local_management(&app))
        .transpose()?;
    drop(app);
    let targets = remote::targets(local, remote).await;
    if !args.has_flag(CLUSTER) {
        return remote::stat(targets, json).await;
    }
    match targets.as_slice() {
        [target] => cluster::stat(target, json).await,
        _ => Err(usage_error(format!(
            "--cluster asks exactly one node, but --remote resolved to {} addresses",
            targets.len()
        ))),
    }
}
