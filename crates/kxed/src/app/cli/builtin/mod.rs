//! 要拿到 `App` 本身的内建命令：读 App 的登记与配置（about、routes、config、credentials），或自己决定是否启动（doctor、stat）。
//! 不需要 `App` 的内建命令（`event list`）与 capability、plugin 的命令一样写 `#[derive(Command)]`。

mod about;
mod ai;
mod config;
mod credentials;
mod doctor;
mod drain;
mod events;
mod ingress;
mod maintenance;
mod probe;
mod redact;
mod routes;
mod setup;
#[cfg(test)]
mod tests;

pub(crate) use super::exit::config_failure as config_error;

use crate::{App, AppErr};
use futures_util::future::BoxFuture;
use kxed_core::ConfigRepository;
use kxed_core::command::{
    ArgKind, ArgSpec, CommandTier, Output, ParsedArgs, RouteKind, usage_error,
};
use std::net::SocketAddr;
use std::time::Duration;

pub(crate) type BuiltinFuture = BoxFuture<'static, Result<BuiltinOutcome, AppErr>>;

/// 一条内建命令。`run` 拿到已应用 `--env` 的 App：离线档只读声明与配置，启动档经 `App::run_booted` 启动。
/// 全局 `--json` 也以 flag `json` 写进 `ParsedArgs`，命令据此选择结果的形状。
pub(crate) struct Builtin {
    pub(crate) path: &'static [&'static str],
    pub(crate) about: &'static str,
    pub(crate) args: &'static [ArgSpec],
    /// 值可省的 Value 参数：裸写时 ParsedArgs 收到空串。
    pub(crate) optional_values: &'static [&'static str],
    pub(crate) tier: CommandTier,
    pub(crate) run: fn(App, ParsedArgs) -> BuiltinFuture,
}

/// 命令结果与退出码；`config check` FAIL 时 `code` 是 78，输出照常渲染。
pub(crate) struct BuiltinOutcome {
    pub(crate) output: Output,
    pub(crate) code: u8,
    /// 结果已经得到之后才报的失败（命令体做到一半被打断，或停机收尾失败）：结果照常写出，再报这个错误并按它退出。
    pub(crate) after: Option<AppErr>,
}

impl BuiltinOutcome {
    /// `Output::failed` 的结果以 1 退出，`Output::interrupted` 的结果按它带的错误退出，其余以 0 退出。
    pub(crate) fn ok(output: impl Into<Output>) -> Self {
        let output = output.into();
        let code = if output.is_failed() {
            super::exit::FAILURE
        } else {
            super::exit::SUCCESS
        };
        let after = output.error().cloned();
        Self {
            output,
            code,
            after,
        }
    }

    pub(crate) fn with_code(output: Output, code: u8) -> Self {
        Self {
            output,
            code,
            after: None,
        }
    }
}

/// 分发器按路径认出 `config check`：命令冲突与日志变量的错误由它的报告列出，不在分发时提前结束。
pub(crate) const CONFIG_CHECK: [&str; 2] = ["config", "check"];

pub(crate) const BUILTINS: &[Builtin] = &[
    about::ABOUT,
    ai::DESCRIBE,
    ai::CREATE,
    ai::DOCS_SHOW,
    ai::PAGE_PLAN,
    routes::ROUTES,
    config::CHECK,
    config::SHOW,
    credentials::SHOW,
    credentials::UPDATE,
    doctor::DOCTOR,
    drain::DRAIN,
    probe::READY,
    probe::LIVE,
    setup::SETUP,
    setup::INSTALL,
    setup::UNINSTALL,
    setup::SERVICE_ADD,
    setup::SERVICE_UPDATE,
    setup::SERVICE_SHOW,
    setup::SERVICE_START,
    setup::SERVICE_STOP,
    setup::SERVICE_RESTART,
    setup::SERVICE_ENABLE,
    setup::SERVICE_DISABLE,
    setup::SERVICE_STATUS,
    setup::SERVICE_REMOVE,
    setup::SERVICE_RUN,
    super::stat::STAT,
];

/// 离线命令同步算完结果，包成 `Builtin::run` 要的 future。
pub(crate) fn ready(result: Result<BuiltinOutcome, AppErr>) -> BuiltinFuture {
    Box::pin(std::future::ready(result))
}

/// 加载失败按配置错误退出 78。
pub(crate) fn load(app: &App) -> Result<ConfigRepository, AppErr> {
    app.loader().load().map_err(config_error)
}

/// WebSocket 单独绑定的地址：开着公开连接、有 WebSocket 路由且配了地址时才有，否则与 HTTP 同端口。
/// 应用的路由与 plugin 经 `Plugin::routes` 报出的 WebSocket 路由（start 时并入同一张表）都算；`about`、`routes` 与 `config check` 共用这一判定。
pub(crate) fn separate_ws(
    app: &App,
    repository: &ConfigRepository,
    configured: Option<SocketAddr>,
    public: bool,
) -> Option<SocketAddr> {
    let has_ws_routes = || {
        app.router.has_ws_routes(repository)
            || kxed_runtime::procedure::route_table(
                repository,
                app.api_version,
                app.serves_plugin_procedures(),
            )
            .is_ok_and(|routes| routes.iter().any(|route| route.kind == RouteKind::Ws))
            || app
                .plugins
                .routes(repository)
                .into_iter()
                .any(|(_, routes)| {
                    routes
                        .is_ok_and(|routes| routes.iter().any(|route| route.kind == RouteKind::Ws))
                })
    };
    app.ws_addr
        .or(configured)
        .filter(|_| public && has_ws_routes())
}

pub(crate) const fn optional(
    name: &'static str,
    kind: ArgKind,
    help: &'static str,
    value_name: &'static str,
) -> ArgSpec {
    ArgSpec {
        name,
        kind,
        long: match kind {
            ArgKind::Positional => None,
            _ => Some(name),
        },
        short: None,
        help,
        value_name: Some(value_name),
        required: false,
        multiple: false,
        default: None,
        conflicts_with: &[],
        requires: &[],
        required_unless: &[],
        validate: None,
    }
}

pub(crate) const fn flag(name: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        name,
        kind: ArgKind::Flag,
        long: Some(name),
        short: None,
        help,
        value_name: None,
        required: false,
        multiple: false,
        default: None,
        conflicts_with: &[],
        requires: &[],
        required_unless: &[],
        validate: None,
    }
}

/// `kxed_runtime::task::task_plugin::TaskPlugin` -> `TaskPlugin`；泛型参数里的路径不拆。
pub(crate) fn short_type_name(path: &str) -> &str {
    let outer = path.split('<').next().unwrap_or(path);
    let start = outer.rfind("::").map_or(0, |at| at + 2);
    &path[start..]
}

/// 解析 CLI 可选时长参数（如 `--timeout`、`--interval`、`--backoff`），未传时返回 `default`。
pub(crate) fn parse_duration_arg(
    args: &ParsedArgs,
    name: &'static str,
    default: Duration,
) -> Result<Duration, AppErr> {
    let Some(raw): Option<String> = args
        .value(name)
        .map_err(|error| usage_error(error.to_string()))?
    else {
        return Ok(default);
    };
    kxed_duration::parse_duration(&raw)
        .map_err(|error| usage_error(format!("invalid --{name} value {raw:?}: {error}")))
}
