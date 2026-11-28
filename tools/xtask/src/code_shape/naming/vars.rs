//! 环境变量名：测试与基准变量写 `KXED_TEST_<域或工具>_*`、`KXED_BENCH_<工具或域>_*`，`benchmark/` 下的单下划线变量
//! 都是基准变量，整数时长的单位后缀只用 `_SECS`、`_MS`；`.env` 与 Caddyfile 里的单下划线变量只有 NAMING 第 5 节列出的几类。

use super::exceptions::{HISTORY_REGISTRIES, HOST_VARIABLES};
use crate::docs_check::env_names::{is_allowed_in_documents, is_tool_or_host, BOOTSTRAP};

const PREFIX: &str = "KXED_";
const ORDERED: &[&str] = &["TEST", "BENCH"];
const BENCHMARK: &str = "benchmark/";
const BENCH_PREFIXES: &[&str] = &["KXED_BENCH_", "KXED_TEST_"];
/// 整数时长只写这两个单位后缀。
const DURATION_UNITS: &[&str] = &["SECS", "MS"];
/// 其余写法的时间单位后缀。
const OTHER_UNITS: &[&str] = &[
    "MILLIS",
    "MILLISECONDS",
    "MSEC",
    "MSECS",
    "SEC",
    "SECOND",
    "SECONDS",
    "MINUTE",
    "MINUTES",
    "MINS",
    "HOUR",
    "HOURS",
    "MICROS",
    "NANOS",
];
/// 测试代码里读写环境变量的写法；只出现在字符串里的 `KXED_LOCALE=..` 这类 cookie 不是变量。shell 脚本里的每个名字都是变量。
const ENV_ACCESS: &[&str] = &[
    "env::var(",
    "env::var_os(",
    ".env(",
    ".env_remove(",
    "set_var(",
    "remove_var(",
    ": &str = \"",
    "process.env.",
];
const SHELL: &str = ".sh";
/// systemd `EnvironmentFile` 与 Caddy 配置里的变量名照抄进主机环境，单下划线的 `KXED_` 名字会被读成配置键。
const ENVIRONMENT_FILE: &str = ".env";
const CADDYFILE: &str = "Caddyfile";
/// 浏览器端到端用例不在 `tests/` 目录下，同样是测试代码。
const BROWSER_END_TO_END: &str = "/e2e/";
/// 测试变量规则覆盖的源码根；`tools/` 的夹具字符串本来就是被检查的样本。
const TEST_ROOTS: &[&str] = &[
    "crates/",
    "capabilities/",
    "plugins/",
    "examples/",
    "tests/",
];

/// 单下划线的 `KXED_<X>_TEST_..` 与 `KXED_<X>_BENCH_..` 把域写在了前面，gate 按 `KXED_TEST_` 前缀清除变量时清不到。
pub(super) fn env_failures(name: &str, lines: &[&str]) -> Vec<String> {
    if HISTORY_REGISTRIES
        .iter()
        .any(|registry| name.starts_with(registry))
    {
        return Vec::new();
    }
    let benchmark = name.starts_with(BENCHMARK);
    let test = (super::is_test_path(name) || name.contains(BROWSER_END_TO_END))
        && TEST_ROOTS.iter().any(|root| name.starts_with(root));
    let shell = name.ends_with(SHELL);
    let host_file = name.ends_with(ENVIRONMENT_FILE) || name.rsplit('/').next() == Some(CADDYFILE);
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let accessed = shell || ENV_ACCESS.iter().any(|access| line.contains(access));
        for variable in variables(line) {
            let segments: Vec<&str> = variable.split('_').collect();
            let reordered = segments.len() > 3
                && ORDERED.contains(&segments[2])
                && !ORDERED.contains(&segments[1]);
            if reordered {
                let fixed = format!(
                    "KXED_{}_{}_{}",
                    segments[2],
                    segments[1],
                    segments[3..].join("_")
                );
                failures.push(format!(
                    "{name}:{}: `{variable}` puts the domain before {}; write `{fixed}`",
                    index + 1,
                    segments[2]
                ));
            }
            let unit = segments.last().copied().unwrap_or_default();
            if segments.len() > 2 && OTHER_UNITS.contains(&unit) {
                failures.push(format!("{name}:{}: `{variable}` ends with _{unit}; integer durations end with _{} or _{}", index + 1, DURATION_UNITS[1], DURATION_UNITS[0]));
            }
            let bench = BENCH_PREFIXES
                .iter()
                .any(|prefix| variable.starts_with(prefix));
            let allowed =
                bench || BOOTSTRAP.contains(&variable) || HOST_VARIABLES.contains(&variable);
            if benchmark && !allowed {
                failures.push(format!("{name}:{}: `{variable}` is a benchmark variable; name it `KXED_BENCH_<tool or domain>_*`", index + 1));
            }
            if host_file && !is_allowed_in_documents(variable) {
                failures.push(format!("{name}:{}: `{variable}` is not a bootstrap, build, test, tool or host variable; name a proxy or shell value without the `KXED_` prefix and set config keys as `KXED__<NS>__<PATH>`", index + 1));
            }
            if test && accessed && !allowed && !reordered && !is_tool_or_host(variable) {
                failures.push(format!("{name}:{}: `{variable}` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`", index + 1));
            }
        }
    }
    failures
}

/// 行里以 `KXED_` 开头、前面不是标识符字符的单下划线变量名；`KXED__` 开头的是配置键变量，另有规则。
fn variables(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, _) in line.match_indices(PREFIX) {
        let before = line[..at].chars().next_back();
        if before.is_some_and(|character| character.is_ascii_alphanumeric() || character == '_') {
            continue;
        }
        let rest = &line[at..];
        let end = rest
            .find(|character: char| {
                !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
            })
            .unwrap_or(rest.len());
        let variable = &rest[..end];
        if !variable.starts_with("KXED__") && variable.len() > PREFIX.len() {
            found.push(variable);
        }
    }
    found
}
