//! 返回 `bool` 的公开函数与 `pub trait` 块内的方法要么是谓词，要么是报告「是否生效」的动作：谓词以 `is_`、`has_`、`can_`、`should_`、`may_`
//! 开头或首词是第三人称动词（`accepts`、`matches`），动作以动词开头（`set_`、`begin_`、`insert_`）。规则见 `docs/maintainers/NAMING.md` 第 3 节。

use super::identifier;
use super::types::production;

const PREDICATES: &[&str] = &["is", "has", "can", "should", "may"];
/// 改变状态后返回「是否生效」的动作首词；谓词不用这些词开头。`verify`、`authorize` 读作纯判定，不在其中。
#[rustfmt::skip]
const ACTIONS: &[&str] = &[
    "adopt", "append", "apply", "begin", "cancel", "dispatch", "evict", "expire", "finish", "hand", "insert", "install", "join", "mark", "push", "put", "queue", "register", "render", "report", "resolve", "set", "shrink", "shutdown", "sweep", "wait",
];
/// 读作判定的第三人称动词首词。按词登记而不按 `s` 结尾放行，`options`、`fields_ready` 这类复数名词首词才会被拦住。
#[rustfmt::skip]
const THIRD_PERSON: &[&str] = &[
    "accepts", "acknowledges", "allows", "applies", "awaits", "blocks", "claims", "contains", "covers", "defines", "ends", "exists", "fires", "fits", "holds", "matches", "needs", "opens", "prefers", "reads", "requires", "shows", "skips", "starts", "supports", "uses",
];
/// fuzz 入口返回「这份输入是否解码成功」，不是谓词；内联的 `mod fuzz_entry` 之后同样不看。
const FUZZ: &str = "fuzz";
/// rustfmt 的缩进宽度，`pub trait` 块内方法比 `trait` 行深这么多。
const TRAIT_BODY_INDENT: usize = 4;
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 8;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    if name.contains(FUZZ) {
        return Vec::new();
    }
    let mut failures = Vec::new();
    let mut trait_indent = None;
    for (index, line) in production(lines) {
        if line.contains("mod fuzz_entry") && line.trim_end().ends_with('{') {
            break;
        }
        let function = match trait_indent {
            Some(indent) => {
                if line.trim() == "}" && indentation(line) == indent {
                    trait_indent = None;
                    continue;
                }
                if indentation(line) != indent + TRAIT_BODY_INDENT {
                    continue;
                }
                declared_function(line.trim_start())
            }
            None => {
                let trimmed = line.trim_start();
                let opens =
                    trimmed.starts_with("pub trait ") || trimmed.starts_with("pub unsafe trait ");
                if opens && !trimmed.ends_with(['}', ';']) {
                    trait_indent = Some(indentation(line));
                    continue;
                }
                public_function(line)
            }
        };
        let Some(function) = function else {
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
    declared_function(line.trim_start().strip_prefix("pub ")?)
}

/// 去掉 `const`、`async`、`unsafe` 修饰后 `fn` 声明的函数名；`pub trait` 块内的方法没有 `pub`，同样按公开处理。
fn declared_function(declaration: &str) -> Option<&str> {
    let mut rest = declaration;
    for modifier in ["const ", "async ", "unsafe "] {
        rest = rest.strip_prefix(modifier).unwrap_or(rest);
    }
    let function = identifier(rest.strip_prefix("fn ")?);
    (!function.is_empty()).then_some(function)
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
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
