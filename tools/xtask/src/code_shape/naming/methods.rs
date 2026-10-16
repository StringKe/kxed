//! `_of` 只表示「参数的 X」：由参数推出的值、属性或映射结果。第一个参数是记录 id 的 `_of` 函数是在按 id 操作记录，
//! 那种操作写 `<动词>_<对象>(id)` 或 `find_by_id`。理由与正反例见 `docs/NAMING.md` 第 3 节。

use super::identifier;
use super::types::production;

const FUNCTION: &str = "fn ";
const SUFFIX: &str = "_of";
const RECEIVERS: &[&str] = &["self", "&self", "&mut self", "mut self"];
const ID_TYPES: &[&str] = &["i64", "u64"];
/// 签名跨行时参数表最多看这么多行。
const SIGNATURE_LINES: usize = 6;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        let Some(function) = of_function(line) else {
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
        let is_id = parameter_name == "id"
            || parameter_name.ends_with("_id")
            || ID_TYPES.contains(&parameter_type.trim_start_matches('&'));
        if is_id {
            failures.push(format!("{name}:{}: `{function}` takes the record id `{parameter_name}` first; `_of` names a value derived from its argument, an operation on a record by id is `<verb>_<object>(id)` or `find_by_id`", index + 1));
        }
    }
    failures
}

/// 这一行声明的函数名以 `_of` 结尾时返回函数名；`fn` 前可以有 `pub`、`async`、`const` 等修饰。
fn of_function(line: &str) -> Option<&str> {
    let (before, rest) = line.split_once(FUNCTION)?;
    let modifiers = before.trim();
    let modifiers = match modifiers.strip_prefix("pub(") {
        Some(scoped) => scoped.split_once(')').map_or("", |(_, rest)| rest),
        None => modifiers,
    };
    let declares = modifiers
        .split_whitespace()
        .all(|word| matches!(word, "pub" | "async" | "const" | "unsafe"));
    let function = identifier(rest);
    (declares && function.len() > SUFFIX.len() && function.ends_with(SUFFIX)).then_some(function)
}

/// 第一个非 receiver 参数的原文；没有参数时返回 None。
fn first_parameter<'a>(signature: &'a str, function: &str) -> Option<&'a str> {
    let after = signature.split_once(&format!("{FUNCTION}{function}"))?.1;
    let open = after.find('(')?;
    let close = after.find(')')?;
    let parameters = after.get(open + 1..close)?;
    parameters
        .split(',')
        .map(str::trim)
        .find(|parameter| !parameter.is_empty() && !RECEIVERS.contains(parameter))
}
