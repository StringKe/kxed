//! `docs/NAMING.md` 例外表里由机械规则读取的条目只在这里登记一次；code-shape、manifest-check 与 docs-check
//! 都从这里取例外，docs-check 的 `naming_exceptions` 要求每个名字都出现在 NAMING.md 例外表的第一列。

/// 允许违反类型后缀规则的公开类型：`AppErr` 是全仓核心名字，两个 `Context` 是只携带数据的行业名，两个 `Source` 取 HTML src 语义。
pub(crate) const TYPE_NAMES: &[&str] = &[
    "AppErr",
    "RequestContext",
    "TraceContext",
    "AssetSource",
    "AssetDescriptorSource",
];

/// （manifest 所在目录, package 名）：facade 本名、benchmark 与 fuzz 的包名、xtask 惯例与 livecell 四 crate 布局。
pub(crate) const PACKAGES: &[(&str, &str)] = &[
    ("crates/kxed", "kxed"),
    ("benchmark", "kxed-bench"),
    ("fuzz", "kxed-fuzz"),
    ("tools/xtask", "xtask"),
    ("plugins/livecell/engine", "kxed-livecell"),
    ("plugins/i18n/catalog", "kxed-i18n"),
];

/// （xtask 命令, 实现路径）：同一模块承载的另一条命令。
pub(crate) const XTASK_COMMANDS: &[(&str, &str)] = &[("release", "gate::release")];

/// 文件名由外部工具规定的 Markdown 目录。
pub(crate) const DOC_DIRECTORIES: &[&str] = &[".github/", ".stdai/"];

/// 登记已删除旧名的名单，内容本来就是旧写法。
pub(crate) const HISTORY_REGISTRIES: &[&str] = &[
    "tools/xtask/src/docs_check/removed_names.rs",
    "tools/xtask/src/docs_check/renames.rs",
];

/// Alertmanager dead-man's switch 的约定名。
pub(crate) const ALERTS: &[&str] = &["Watchdog"];

/// 不带情形词的 HTTP 通用错误码。
pub(crate) const ERROR_CODES: &[&str] = &["app_error"];

/// 照抄上游缓存库术语的配置键（moka 的 time_to_live 与 time_to_idle 成对）。
pub(crate) const CONFIG_KEYS: &[&str] = &["cache.time_to_idle"];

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
        .chain(ALERTS.iter().copied())
        .chain(ERROR_CODES.iter().copied())
        .chain(CONFIG_KEYS.iter().copied())
        .collect()
}
