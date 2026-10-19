//! 返回 `bool` 的公开函数要么是谓词，要么是报告「是否生效」的动作：谓词以 `is_`、`has_`、`can_`、`should_`、`may_`
//! 开头或首词是第三人称动词（`accepts`、`matches`），动作以动词开头（`set_`、`begin_`、`insert_`）。规则见 `docs/NAMING.md` 第 3 节。

use super::identifier;
use super::types::production;

const PREDICATES: &[&str] = &["is", "has", "can", "should", "may"];
/// 改变状态后返回「是否生效」的动作首词；谓词不用这些词开头。`verify`、`authorize` 读作纯判定，不在其中。
#[rustfmt::skip]
const ACTIONS: &[&str] = &[
    "adopt", "apply", "begin", "cancel", "evict", "expire", "finish", "hand", "insert", "install", "join", "mark", "put", "queue", "register", "report", "resolve", "set", "shrink", "shutdown", "sweep", "wait",
];
/// 读作判定的第三人称动词首词。按词登记而不按 `s` 结尾放行，`options`、`fields_ready` 这类复数名词首词才会被拦住。
#[rustfmt::skip]
const THIRD_PERSON: &[&str] = &[
    "accepts", "acknowledges", "allows", "applies", "awaits", "blocks", "claims", "contains", "covers", "defines", "exists", "fires", "holds", "matches", "needs", "opens", "reads", "requires", "shows", "skips", "starts", "supports", "uses",
];
/// fuzz 入口返回「这份输入是否解码成功」，不是谓词；内联的 `mod fuzz_entry` 之后同样不看。
const FUZZ: &str = "fuzz";
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 8;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    if name.contains(FUZZ) {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        if line.contains("mod fuzz_entry") && line.trim_end().ends_with('{') {
            break;
        }
        let Some(function) = public_function(line) else {
            continue;
        };
        if function.starts_with(FUZZ) || !returns_bool(&lines[index..]) || is_named(function) {
            continue;
        }
        failures.push(format!("{name}:{}: `{function}` returns bool; name a predicate `is_*`, `has_*`, `can_*`, `should_*`, `may_*` or start it with a third-person verb (`accepts`, `matches`) registered in predicates::THIRD_PERSON, and an action that reports whether it took effect with its verb (`set_*`, `begin_*`)", index + 1));
    }
    failures
}

/// `pub fn`、`pub const fn`、`pub async fn` 声明的函数名；`pub(crate)` 这类受限可见性不算公开。
fn public_function(line: &str) -> Option<&str> {
    let mut rest = line.trim_start().strip_prefix("pub ")?;
    for modifier in ["const ", "async ", "unsafe "] {
        rest = rest.strip_prefix(modifier).unwrap_or(rest);
    }
    let function = identifier(rest.strip_prefix("fn ")?);
    (!function.is_empty()).then_some(function)
}

/// 签名到 `{` 或 `;` 为止，去掉 `where` 子句后以 `-> bool` 结尾；参数里 `impl Fn(..) -> bool` 不算返回值。
fn returns_bool(lines: &[&str]) -> bool {
    let signature = lines
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let end = signature.find(['{', ';']).unwrap_or(signature.len());
    let head = &signature[..end];
    let head = head.split(" where ").next().unwrap_or(head);
    head.trim_end().ends_with("-> bool")
}

fn is_named(function: &str) -> bool {
    let first = function.split('_').next().unwrap_or(function);
    PREDICATES.contains(&first) || ACTIONS.contains(&first) || THIRD_PERSON.contains(&first)
}
