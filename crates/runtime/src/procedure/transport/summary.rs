//! 对外 procedure 的授权摘要：启动日志、`rpc list` 与 `rpc plan` 读同一份判定。

use super::config::RpcConfig;
use crate::procedure::{procedures, ProcedureDescriptor, BUILTIN_PREFIXES};
use axum::http::StatusCode;
use kxed_core::command::CommandExit;
#[cfg(feature = "procedure-client")]
use kxed_core::plugin::PluginError;
use kxed_core::AppErr;

pub(crate) fn exposure(descriptor: &ProcedureDescriptor) -> &'static str {
    if descriptor.internal {
        "internal"
    } else if descriptor.public {
        "public"
    } else {
        "signed in"
    }
}

/// 组之间用 `+`（都要满足），组内用 `|`（任一满足）。
pub(crate) fn groups(groups: &[&[&str]]) -> String {
    groups
        .iter()
        .map(|group| group.join("|"))
        .collect::<Vec<_>>()
        .join(" + ")
}

pub(crate) fn layers(descriptor: &ProcedureDescriptor) -> String {
    descriptor
        .layers
        .iter()
        .map(|used| used.name)
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) fn position(descriptor: &ProcedureDescriptor) -> String {
    format!("{:?}", descriptor.position).to_lowercase()
}

/// 对外且只要求登录、没有 `role`、`permission`、`can` 的应用 procedure：任何登录用户都能调用。
pub(crate) fn open_to_any_signed_in(descriptor: &ProcedureDescriptor) -> bool {
    let access = &descriptor.access;
    !descriptor.internal
        && !descriptor.public
        && access.roles.is_empty()
        && access.permissions.is_empty()
        && access.can.is_empty()
        && !BUILTIN_PREFIXES
            .iter()
            .any(|prefix| descriptor.name.starts_with(prefix))
}

/// 一次放置判定的结论与原因，`rpc plan` 逐行打印。
pub(crate) fn placement(config: &RpcConfig, descriptor: &ProcedureDescriptor) -> (String, String) {
    let name = descriptor.name;
    let Some(remote) = &config.remote else {
        return (
            "local".to_owned(),
            "no rpc.remote, so everything runs here".to_owned(),
        );
    };
    if descriptor.internal {
        return (
            "local".to_owned(),
            "internal procedures never leave the process".to_owned(),
        );
    }
    match config
        .local
        .iter()
        .find(|prefix| name.starts_with(prefix.as_str()))
    {
        Some(prefix) => (
            "local".to_owned(),
            format!("matches rpc.local prefix `{prefix}`"),
        ),
        None => ("remote".to_owned(), format!("forwarded to {remote}")),
    }
}

/// 不匹配任何已注册对外 procedure 的 `rpc.local` 前缀，启动期的 `check_local` 与 `rpc plan` 读这一份判定。
pub(crate) fn unmatched_prefixes(config: &RpcConfig) -> Vec<&str> {
    let names = super::document::names();
    config
        .local
        .iter()
        .map(String::as_str)
        .filter(|prefix| !names.iter().any(|name| name.starts_with(prefix)))
        .collect()
}

const PLACEMENT_CONFLICT_CODE: &str = "rpc_placement_conflict";

/// 放置与配置或远程描述对不上的统一错误：HTTP 500、code `rpc_placement_conflict`，命令进程按配置错误以 78 退出。
/// 桌面端首次登录与 `rpc plan` 直接返回它，`problems` 列出全部名字或前缀。
pub fn placement_conflict(problems: impl Into<String>) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, problems)
        .with_code(PLACEMENT_CONFLICT_CODE)
        .with_command_exit(CommandExit::Config)
}

/// 启动失败的放置冲突带同一个 [`placement_conflict`]，类别是配置错误，进程以 78 退出。
#[cfg(feature = "procedure-client")]
pub(crate) fn startup_conflict(problems: String) -> PluginError {
    PluginError::config_rejected(placement_conflict(problems))
}

pub(crate) fn unmatched_message(prefixes: &[&str]) -> String {
    prefixes
        .iter()
        .map(|prefix| format!("rpc.local prefix `{prefix}` matches no registered procedure"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 为 CLI 提供 `rpc_placement_conflict` 的修复说明，不改动错误正文自身。
pub fn placement_remediation() -> Option<String> {
    let mut internal: Vec<&str> = procedures()
        .map(|registration| registration.descriptor)
        .filter(|descriptor| descriptor.internal)
        .map(|descriptor| descriptor.name)
        .collect();
    internal.sort_unstable();
    let mut external: Vec<&str> = super::document::names();
    external.sort_unstable();
    let mut parts = Vec::new();
    if !internal.is_empty() {
        parts.push(format!(
            "internal procedures ({}) always run in-process and must not be listed in rpc.local",
            internal.join(", ")
        ));
    }
    if external.is_empty() {
        parts.push("no external procedures are registered in this binary; clear rpc.local in config/rpc.toml (or KXED__RPC__LOCAL)".to_owned());
    } else {
        let preview: Vec<&str> = external.iter().copied().take(8).collect();
        let suffix = if external.len() > 8 { ", ..." } else { "" };
        parts.push(format!(
            "update rpc.local in config/rpc.toml (or KXED__RPC__LOCAL) to match external procedures ({}{suffix})",
            preview.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// 启动时写一次：每个对外 procedure 一行，最后点名对任何登录用户开放的名字。
pub(crate) fn log_startup(config: &RpcConfig) {
    let mut listed: Vec<_> = procedures()
        .map(|registration| registration.descriptor)
        .filter(|descriptor| !descriptor.internal)
        .collect();
    listed.sort_by_key(|descriptor| descriptor.name);
    for descriptor in &listed {
        let access = &descriptor.access;
        tracing::info!(
            procedure = descriptor.name,
            kind = ?descriptor.kind,
            exposure = exposure(descriptor),
            role = %groups(access.roles),
            permission = %groups(access.permissions),
            can = %groups(access.can),
            rate_limit = %layers(descriptor),
            position = %position(descriptor),
            placement = %placement(config, descriptor).0,
            "rpc procedure access"
        );
    }
    let open: Vec<_> = listed
        .iter()
        .filter(|descriptor| open_to_any_signed_in(descriptor))
        .map(|descriptor| descriptor.name)
        .collect();
    if !open.is_empty() {
        tracing::info!(
            procedures = %open.join(", "),
            "these procedures need a login but no role, permission or can: every signed-in user may call them; add role or permission when only some users should"
        );
    }
}
