//! 环境变量、span 与 xtask 命令名：测试与基准变量写 `KXED_TEST_<域或工具>_*`、`KXED_BENCH_<工具或域>_*`，`benchmark/` 下的单下划线变量
//! 都是基准变量，整数时长的单位后缀只用 `_SECS`、`_MS`；span 名是点分小写的 `<域>.<动作>`；xtask 命令以实现模块名开头，入口函数叫 `run`。

use super::exceptions::{HISTORY_REGISTRIES, HOST_VARIABLES, XTASK_COMMANDS};
use crate::docs_check::env_names::{is_tool_or_host, BOOTSTRAP};

pub(super) const XTASK_MAIN: &str = "tools/xtask/src/main.rs";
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
/// span 宏与经 `kxed_core::trace::instrument(parent, name)` 交给 facade 的远端父 span。
const SPAN_CALLS: &[&str] = &["span!(", "trace::instrument("];
/// 名字前面的 `parent:`、`Level::INFO,` 最多占这么多行。
pub(super) const SPAN_LINES: usize = 3;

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

/// `info_span!("task.run")`、`span!(Level::INFO, "http.request")` 与 `trace::instrument(parent, "event.handle")` 的名字；`target:` 后的字面量不是名字。
pub(super) fn span_failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if super::is_comment(line) {
            continue;
        }
        let Some(rest) = SPAN_CALLS
            .iter()
            .find_map(|call| line.split_once(call).map(|(_, rest)| rest))
        else {
            continue;
        };
        let following = lines.iter().skip(index + 1).take(SPAN_LINES).copied();
        let arguments: String = std::iter::once(rest).chain(following).collect();
        let Some(span) = span_name(&arguments) else {
            continue;
        };
        if !is_dotted(span) {
            failures.push(format!(
                "{name}:{}: span `{span}` is not a dotted lowercase `<domain>.<action>` name",
                index + 1
            ));
        }
    }
    failures
}

pub(super) fn span_name(arguments: &str) -> Option<&str> {
    let mut rest = arguments;
    loop {
        let (before, after) = rest.split_once('"')?;
        let (literal, tail) = after.split_once('"')?;
        if !before.trim_end().ends_with("target:") {
            return Some(literal);
        }
        rest = tail;
    }
}

fn is_dotted(span: &str) -> bool {
    let mut parts = span.split('.');
    let domain = parts.next().unwrap_or_default();
    let actions: Vec<&str> = parts.collect();
    !domain.is_empty()
        && domain.bytes().all(|byte| byte.is_ascii_lowercase())
        && !actions.is_empty()
        && actions.iter().all(|action| {
            !action.is_empty()
                && action
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        })
}

/// `"code-shape" => code_shape::run(args)` 一类分支：命令名以模块名开头，入口函数叫 `run`。
pub(super) fn xtask_command_failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some((command, rest)) = branch(line) else {
            continue;
        };
        let Some(path) = rest
            .split(|character: char| {
                !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
            })
            .find(|token| token.contains("::"))
        else {
            continue;
        };
        if XTASK_COMMANDS.contains(&(command, path)) {
            continue;
        }
        let module = path
            .split("::")
            .next()
            .unwrap_or_default()
            .replace('_', "-");
        let entry = path.rsplit("::").next().unwrap_or_default();
        if !command.starts_with(&module) || entry != "run" {
            failures.push(format!("{name}:{}: `{command}` dispatches to `{path}`; name the command after its module `{module}` and call the module's `run`", index + 1));
        }
    }
    failures
}

/// `"<command>" => <rest>` 的命令名与箭头后的文本。
fn branch(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('"')?;
    let (command, rest) = rest.split_once('"')?;
    let rest = rest.trim_start().strip_prefix("=>")?;
    let kebab = !command.is_empty()
        && command
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    kebab.then_some((command, rest))
}
