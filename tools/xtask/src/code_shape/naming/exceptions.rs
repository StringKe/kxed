//! `docs/maintainers/NAMING.md` 例外表里由机械规则读取的条目只在这里登记一次；code-shape、manifest-check 与 docs-check
//! 都从这里取例外，docs-check 的 `naming_exceptions` 要求每个名字都出现在 NAMING.md 例外表的第一列。

/// 允许违反类型后缀规则的公开类型，逐个理由见 NAMING 例外表：核心名字 `AppErr`、只携带数据的三个 `Context`、
/// 路由授权声明 `RouteAuthDecl`、取 HTML src 语义与 type-erased 提供者的三个 `Source`、路由参数 `ChannelParams`，以及按行业叫法命名的错误类型。
pub(crate) const TYPE_NAMES: &[&str] = &[
    "AppErr",
    "AuthContext",
    "KxedSsrContext",
    "KxedSsrHydrateContext",
    "RequestContext",
    "TraceContext",
    "RouteAuthDecl",
    "AssetSource",
    "AssetDescriptorSource",
    "SchemaSource",
    "ChannelParams",
    "Reject",
    "RemoteRejection",
    "TaskFailure",
    "SideEffectFailure",
    "ValidationRejection",
    "Exit",
];

/// （manifest 所在目录, package 名）：facade 本名、benchmark 与 fuzz 的包名、xtask 惯例。
pub(crate) const PACKAGES: &[(&str, &str)] = &[
    ("crates/kxed", "kxed"),
    ("clients/core", "kxed-client-core"),
    ("clients/tauri", "kxed-tauri"),
    ("clients/webview", "kxed-webview"),
    ("benchmark", "kxed-bench"),
    ("fuzz", "kxed-fuzz"),
    ("tools/xtask", "xtask"),
];

/// （xtask 命令, 实现路径）：同一模块承载的另一条命令。
pub(crate) const XTASK_COMMANDS: &[(&str, &str)] = &[("release", "gate::release")];

/// 文件名由外部工具规定的 Markdown 目录。
pub(crate) const DOC_DIRECTORIES: &[&str] = &[".github/", ".claude/"];

/// 登记已删除旧名的名单目录，内容本来就是旧写法；按路径前缀匹配。
pub(crate) const HISTORY_REGISTRIES: &[&str] = &["tools/xtask/src/docs_check/renames/"];

/// `benchmark/` 里读取、但不属于某个基准工具的宿主专属变量：本机 Chrome 路径同时给 doctor、gate 与 Livecell 浏览器用例使用。
pub(crate) const HOST_VARIABLES: &[&str] = &["KXED_BROWSER_CHROME"];

/// 只给进程测试用的夹具 crate：命令名是测试场景名，不编进任何应用，不按运维命令的动作表命名。
pub(crate) const COMMAND_FIXTURES: &[&str] = &["crates/smoke/"];

/// Alertmanager dead-man's switch 的约定名。
pub(crate) const ALERTS: &[&str] = &["Watchdog"];

/// 不带情形词的 HTTP 通用错误码。
pub(crate) const ERROR_CODES: &[&str] = &["app_error"];

/// 沿用既有叫法的配置键：缓存照抄 moka 的 time_to_live/time_to_idle，identity 保留整数秒字段名。
pub(crate) const CONFIG_KEYS: &[&str] = &[
    "cache.time_to_idle",
    "identity.policy.credentials.oauth.telegram_max_age_secs",
    "identity.policy.credentials.totp.pending_ttl_secs",
    "identity.policy.sessions.app_device.absolute_ttl_secs",
    "identity.policy.sessions.app_device.idle_ttl_secs",
    "identity.policy.sessions.guest.absolute_ttl_secs",
    "identity.policy.sessions.recent_auth_ttl_secs",
    "identity.policy.sessions.session_ticket_ttl_secs",
    "identity.policy.sessions.web.absolute_ttl_secs",
    "identity.policy.sessions.web.idle_ttl_secs",
    "identity.policy.sessions.web.last_seen_throttle_secs",
    "identity.session_read_cache_ttl_secs",
];

/// plugin 上登记业务组件的动词：每次调用登记一个 guard、迁移器、seeder 或页面，与 `App::plugin` 同属装配 DSL，不是配置项。
pub(crate) const PLUGIN_REGISTRATIONS: &[&str] = &[
    "bridge_event",
    "cacheable_page",
    "guard",
    "migrate",
    "migrate_of",
    "page",
    "seed",
    "seed_of",
];

/// SDUI 里收 `bool` 的 `_if`：节点是不带渲染 ctx 的纯数据，取值在事件里按值算出。
pub(crate) const BOOL_CONDITIONS: &[&str] = &["TreeNode::disabled_if"];

/// NAMING.md 例外表必须写到的全部名字。
pub(crate) fn names() -> Vec<&'static str> {
    let pairs = PACKAGES.iter().map(|(_, name)| *name);
    let commands = XTASK_COMMANDS.iter().map(|(_, path)| *path);
    TYPE_NAMES
        .iter()
        .copied()
        .chain(pairs)
        .chain(commands)
        .chain(DOC_DIRECTORIES.iter().copied())
        .chain(HISTORY_REGISTRIES.iter().copied())
        .chain(HOST_VARIABLES.iter().copied())
        .chain(COMMAND_FIXTURES.iter().copied())
        .chain(ALERTS.iter().copied())
        .chain(ERROR_CODES.iter().copied())
        .chain(CONFIG_KEYS.iter().copied())
        .chain(PLUGIN_REGISTRATIONS.iter().copied())
        .chain(BOOL_CONDITIONS.iter().copied())
        .collect()
}
