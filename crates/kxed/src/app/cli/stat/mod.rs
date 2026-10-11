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

fn run(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(stat(app, args))
}

async fn stat(app: App, args: ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let remote = args.raw(REMOTE);
    let json = args.flag("json");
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
    if !args.flag(CLUSTER) {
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
