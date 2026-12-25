//! `_of` 只表示「参数的 X」，第一个参数是记录 id 的 `_of` 函数是在按 id 操作记录，那种操作写 `<动词>_<对象>(id)` 或 `find_by_id`；
//! `_in` 的参数里给出已有的上下文、租户或范围，第一个参数是调用方连接或事务的写 `_within`。理由与正反例见 `docs/maintainers/NAMING.md` 第 3 节。
//! 限时变体只有 `x_for(Duration)` 与 `x_by(Instant)` 两种写法，`_for` 函数的第一个参数不是 `Instant`；按名字选实例的方法写 `x_of(name)`。

use super::identifier;
use super::types::production;

const FUNCTION: &str = "fn ";
const RECEIVERS: &[&str] = &["self", "&self", "&mut self", "mut self"];
const ID_TYPES: &[&str] = &["i64", "u64"];
const TRANSACTION_NAMES: &[&str] = &["connection", "conn", "db", "transaction", "txn"];
/// 方法收这些参数名时是在按名字选 guard、具名连接这类实例。
const INSTANCE_NAMES: &[&str] = &["guard", "name"];
/// 签名跨行时参数表最多看这么多行。
const SIGNATURE_LINES: usize = 6;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        if let Some(function) = suffixed_function(line, "_with_timeout") {
            failures.push(format!("{name}:{}: `{function}` is a time-limited variant; take a `Duration` as `<verb>_for(timeout)` or an `Instant` as `<verb>_by(deadline)`", index + 1));
        }
        if let Some(function) = suffixed_function(line, "_locally") {
            failures.push(format!("{name}:{}: `{function}` ends with `_locally`; the process-local qualifier is the trailing `_local`, like `is_online_local` (docs/maintainers/NAMING.md section 4)", index + 1));
        }
        if declared_function(line) == Some("localized") {
            failures.push(format!("{name}:{}: a bare `localized` reads as neither an action nor a getter; write `<verb>_localized`, `localized_<noun>` or `new_localized` (docs/maintainers/NAMING.md section 3)", index + 1));
        }
        failures.extend(error_mapping_failure(name, lines, index, line));
        for suffix in ["_of", "_in", "_for"] {
            let Some(function) = suffixed_function(line, suffix) else {
                continue;
            };
            let signature: String = lines[index..]
                .iter()
                .take(SIGNATURE_LINES)
                .copied()
                .collect();
            let Some(parameter) = first_parameter(&signature, function) else {
                continue;
            };
            let (parameter_name, parameter_type) = parameter
                .split_once(':')
                .map_or((parameter, ""), |(left, right)| (left.trim(), right.trim()));
            let parameter_name = parameter_name.trim_start_matches("mut ").trim();
            let line_number = index + 1;
            if suffix == "_of" && takes_record_id(parameter_name, parameter_type) {
                failures.push(format!("{name}:{line_number}: `{function}` takes the record id `{parameter_name}` first; `_of` names a value derived from its argument, an operation on a record by id is `<verb>_<object>(id)` or `find_by_id`"));
            }
            if suffix == "_in" && takes_transaction(parameter_name, parameter_type) {
                failures.push(format!("{name}:{line_number}: `{function}` takes the caller's connection or transaction `{parameter_name}` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`"));
            }
            if suffix == "_for" && takes_instant(parameter_type) {
                failures.push(format!("{name}:{line_number}: `{function}` takes the deadline `{parameter_name}` first; `_for` takes a `Duration`, a deadline is `<verb>_by(deadline)`"));
            }
            if suffix == "_for"
                && INSTANCE_NAMES.contains(&parameter_name)
                && is_selector(&signature, function)
            {
                let bare = function.strip_suffix(suffix).unwrap_or(function);
                failures.push(format!("{name}:{line_number}: `{function}` selects an instance by its `{parameter_name}`; a method that selects by name is `{bare}_of({parameter_name})`"));
            }
        }
    }
    failures
}

/// 错误映射的名字读得出方向：进 `AppErr` 写 `<来源>_error_of(err)` 并返回 `AppErr`，出 `AppErr` 的自由函数写 `into_<目标>_error(err)`。
fn error_mapping_failure(name: &str, lines: &[&str], index: usize, line: &str) -> Option<String> {
    let line_number = index + 1;
    if let Some(function) = suffixed_function(line, "_error_from") {
        return Some(format!(
            "{name}:{line_number}: `{function}` maps an error with `_from`; {DIRECTIONS}"
        ));
    }
    let header: String = lines[index..]
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect();
    let header = header.split('{').next().unwrap_or_default();
    let (inputs, output) = header.rsplit_once("->").unwrap_or((header, ""));
    if let Some(function) = suffixed_function(line, "_error").filter(|f| f.starts_with("into_")) {
        let free = !parameters(header, function)
            .is_some_and(|mut all| all.any(|parameter| RECEIVERS.contains(&parameter)));
        if free && (!inputs.contains("AppErr") || output.contains("AppErr")) {
            return Some(format!(
                "{name}:{line_number}: `{function}` reads as mapping out of `AppErr`, so it takes an `AppErr` side and returns the target error; {DIRECTIONS}"
            ));
        }
        return None;
    }
    let function =
        suffixed_function(line, "_err_of").or_else(|| suffixed_function(line, "_error_of"))?;
    let side = function
        .trim_end_matches("_of")
        .trim_end_matches("_error")
        .trim_end_matches("_err");
    if matches!(side, "app" | "app_err") || !output.contains("AppErr") {
        return Some(format!(
            "{name}:{line_number}: `{function}` reads as mapping the `{side}` error into `AppErr`, so it returns `AppErr`; {DIRECTIONS}"
        ));
    }
    None
}

const DIRECTIONS: &str = "an error mapping into `AppErr` is `<source>_error_of(err)` and one out of `AppErr` is `into_<target>_error(err)`";

fn takes_record_id(name: &str, kind: &str) -> bool {
    name == "id" || name.ends_with("_id") || ID_TYPES.contains(&kind.trim_start_matches('&'))
}

fn takes_transaction(name: &str, kind: &str) -> bool {
    TRANSACTION_NAMES.contains(&name) || kind.contains("Transaction")
}

fn takes_instant(kind: &str) -> bool {
    kind.trim_start_matches('&').rsplit("::").next() == Some("Instant")
}

/// 这一行声明的函数名以 `suffix` 结尾时返回函数名。
fn suffixed_function<'a>(line: &'a str, suffix: &str) -> Option<&'a str> {
    declared_function(line)
        .filter(|function| function.len() > suffix.len() && function.ends_with(suffix))
}

/// 这一行声明的函数名；`fn` 前可以有 `pub`、`async`、`const` 等修饰。
fn declared_function(line: &str) -> Option<&str> {
    let (before, rest) = line.split_once(FUNCTION)?;
    let modifiers = before.trim();
    let modifiers = match modifiers.strip_prefix("pub(") {
        Some(scoped) => scoped.split_once(')').map_or("", |(_, rest)| rest),
        None => modifiers,
    };
    let declares = modifiers
        .split_whitespace()
        .all(|word| matches!(word, "pub" | "async" | "const" | "unsafe"));
    declares.then(|| identifier(rest))
}

/// 第一个非 receiver 参数的原文；没有参数时返回 None。
fn first_parameter<'a>(signature: &'a str, function: &str) -> Option<&'a str> {
    parameters(signature, function)?.find(|parameter| !RECEIVERS.contains(parameter))
}

/// 有 receiver 的方法；另收 `Duration` 的是限时变体（`pause_queue_for(name, duration)`），不是选实例。
fn is_selector(signature: &str, function: &str) -> bool {
    let Some(all) = parameters(signature, function) else {
        return false;
    };
    let all: Vec<&str> = all.collect();
    let receiver = all.iter().any(|parameter| RECEIVERS.contains(parameter));
    let timed = all
        .iter()
        .any(|parameter| parameter.trim_end().ends_with("Duration"));
    receiver && !timed
}

/// 参数表按逗号切开的各项，去掉空项。
fn parameters<'a>(signature: &'a str, function: &str) -> Option<impl Iterator<Item = &'a str>> {
    let after = signature.split_once(&format!("{FUNCTION}{function}"))?.1;
    let open = after.find('(')?;
    let close = after.find(')')?;
    let parameters = after.get(open + 1..close)?;
    Some(
        parameters
            .split(',')
            .map(str::trim)
            .filter(|parameter| !parameter.is_empty()),
    )
}
