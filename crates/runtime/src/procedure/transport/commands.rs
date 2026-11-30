//! `rpc describe` 输出与 `GET /_rpc/_describe` 相同的文档，生成器以它为输入；`rpc list` 列出 procedure 的授权摘要、REST 路由与执行地点，`rpc plan` 打印每个名字在哪里执行与判定依据。

use super::http::RpcState;
use super::summary;
use crate::procedure::registry::{is_hidden_plugin_builtin, plugin_builtins_active};
use crate::procedure::{procedures, ProcedureLayers, ProcedurePlugin, RpcConfig};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

kxed_core::command_group!(
    "rpc",
    "Describe and list the procedures served on HTTP and /_rpc"
);

/// 离线 `rpc describe` 使用的静态元信息：由 facade 在离线命令分发前注入，无需启动 plugin。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RpcDescribeMeta {
    pub api_version: u32,
    pub plugin_builtins: bool,
}

#[derive(Command)]
#[command(
    name = "rpc describe",
    offline,
    owners = [ProcedurePlugin],
    about = "Print the procedure description document that the client generators read",
    long_about = "Offline command (starts no plugins, database or Redis). Produces the same contract document as GET /_rpc/_describe: names, kinds, HTTP routes, input and output schemas and api_version, without role, permission or can values. Runtime ProcedureLayers (such as rate-limit `limits` metadata) are omitted offline. Redirect it to a file or pipe to rpc ts: ./app rpc describe | ./app rpc ts - -"
)]
struct RpcDescribe {}

impl Command for RpcDescribe {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let (api_version, plugin_builtins) = if let Some(meta) = ctx.state::<RpcDescribeMeta>() {
            (meta.api_version, meta.plugin_builtins)
        } else if let Some(state) = ctx.state::<Arc<RpcState>>() {
            (state.api_version(), state.plugin_builtins())
        } else {
            (1, plugin_builtins_active())
        };
        let layers = ctx.state::<ProcedureLayers>();
        Ok(Output::Value(super::document::describe_with(
            api_version,
            layers.as_deref(),
            plugin_builtins,
        )))
    }
}

#[derive(Command)]
#[command(
    name = "rpc list",
    offline,
    owners = [ProcedurePlugin],
    about = "List every procedure with its kind, exposure, HTTP route, access checks, execution position and placement",
    long_about = "placement is local for names under an rpc.local prefix and for internal procedures; with rpc.remote set every other name is forwarded there. Without rpc.remote everything is local."
)]
struct RpcList {}

impl Command for RpcList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let config = ctx.config::<RpcConfig>()?;
        let mut listed: Vec<_> = procedures()
            .map(|registration| registration.descriptor)
            .filter(|descriptor| descriptor.internal || !is_hidden_plugin_builtin(descriptor.name))
            .collect();
        listed.sort_by_key(|descriptor| descriptor.name);
        let mut table = Table::new([
            "name",
            "kind",
            "exposure",
            "http",
            "role",
            "permission",
            "can",
            "rate_limit",
            "position",
            "int64_fields",
            "placement",
        ])
        .empty("This binary declares no procedures.");
        let mut open = Vec::new();
        let mut wide = Vec::new();
        for descriptor in listed {
            if summary::open_to_any_signed_in(descriptor) {
                open.push(descriptor.name);
            }
            let wide_count = super::document::wide_integers(descriptor).len();
            if !descriptor.internal && wide_count > 0 {
                wide.push(descriptor.name);
            }
            let access = &descriptor.access;
            let http = descriptor
                .http
                .map(|route| format!("{} {}", route.method.as_str(), route.path))
                .unwrap_or_default();
            table.push([
                Cell::from(descriptor.name),
                Cell::from(format!("{:?}", descriptor.kind).to_lowercase()),
                Cell::from(summary::exposure(descriptor)),
                Cell::from(http),
                Cell::from(summary::groups(access.roles)),
                Cell::from(summary::groups(access.permissions)),
                Cell::from(summary::groups(access.can)),
                Cell::from(summary::layers(descriptor)),
                Cell::from(summary::position(descriptor)),
                Cell::from(wide_count.to_string()),
                Cell::from(if config.is_local(descriptor.name) {
                    "local"
                } else {
                    "remote"
                }),
            ]);
        }
        if !open.is_empty() {
            table = table.note(format!(
                "signed-in procedures without role, permission or can ({}): any authenticated user may call them; add role = \"..\", permission = \"..\", can = \"..\" or public",
                open.join(", ")
            ));
        }
        if !wide.is_empty() {
            table = table.note(format!(
                "procedures with unbounded 64-bit integer fields ({}): values above 2^53 - 1 lose precision in JavaScript clients; bound them with #[garde(range(max = ..))] or expose them as String",
                wide.join(", ")
            ));
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "rpc plan",
    offline,
    owners = [ProcedurePlugin],
    about = "Print where every procedure executes and why",
    long_about = "placement says whether the name runs in this process or is forwarded to rpc.remote, with the rule that decided it; position is the execution position declared on the procedure (local, dispatch, task or resident), which applies wherever the body runs. Prefixes under rpc.local that match no registered procedure are listed as problems."
)]
struct RpcPlan {}

impl Command for RpcPlan {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let config = ctx.config::<RpcConfig>()?;
        let mut listed: Vec<_> = procedures()
            .map(|registration| registration.descriptor)
            .filter(|descriptor| descriptor.internal || !is_hidden_plugin_builtin(descriptor.name))
            .collect();
        listed.sort_by_key(|descriptor| descriptor.name);
        let mut table = Table::new(["name", "placement", "reason", "position"])
            .empty("This binary declares no procedures.");
        for descriptor in &listed {
            let (placement, reason) = summary::placement(&config, descriptor);
            table.push([
                Cell::from(descriptor.name),
                Cell::from(placement),
                Cell::from(reason),
                Cell::from(summary::position(descriptor)),
            ]);
        }
        let unmatched = summary::unmatched_prefixes(&config);
        if !unmatched.is_empty() {
            return Err(summary::placement_conflict(summary::unmatched_message(
                &unmatched,
            )));
        }
        Ok(table.into())
    }
}
