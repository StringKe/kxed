//! 读一个计数器的公开 getter 与快照字段同形，以 `_total` 结尾（`docs/maintainers/NAMING.md` 第 7 节）；trait impl 不看。
//! 计数 getter 是 `impl <X>Metrics` 里返回 `u64` 的 `pub fn`，以及任一固有 impl 里返回 `u64` 或 `usize`、方法体只读同文件里仅经
//! `fetch_add` 累加的原子，或整个方法体是一个以 `_total(..)` 调用收尾的表达式的 `pub fn`；`Metrics` 块里的 `usize` 是 gauge。

use super::identifier;
use super::types::production;
use std::collections::BTreeSet;

const TYPE_SUFFIX: &str = "Metrics";
const GETTER_SUFFIX: &str = "_total";
/// rustfmt 的缩进宽度，块内方法比 `impl` 行深这么多。
const BODY_INDENT: usize = 4;
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 8;
const INCREMENT: &str = ".fetch_add(";
/// 取值由 kxed 定死的标签（`docs/maintainers/NAMING.md` 第 7 节的标签词表）。
const CLOSED_LABELS: &[&str] = &["operation", "source", "reason", "outcome"];
const TEXT: &[&str] = &["&str", "&'static str", "String", "&String"];
/// 收什么都能编译的转换参数，写错标签值也只读到 0。
const CONVERTING: &[&str] = &["impl AsRef<str>", "impl Into<String>"];
/// 原子上除累加以外的写入；被这样写过的是 gauge、高水位或版本号，不是计数器。
const OVERWRITES: &[&str] = &[
    ".store(",
    ".swap(",
    ".fetch_sub(",
    ".fetch_max(",
    ".fetch_min(",
    ".fetch_update(",
    ".try_update(",
    ".compare_exchange",
];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let counters = counters(lines);
    let mut failures = label_failures(name, lines);
    let mut block = None;
    for (index, line) in production(lines) {
        let Some((indent, metrics)) = block else {
            if let Some(type_name) = inherent_impl(line) {
                block = Some((indentation(line), type_name.ends_with(TYPE_SUFFIX)));
            }
            continue;
        };
        if line.trim() == "}" && indentation(line) == indent {
            block = None;
            continue;
        }
        if indentation(line) != indent + BODY_INDENT {
            continue;
        }
        let Some(rest) = line.trim_start().strip_prefix("pub fn ") else {
            continue;
        };
        let function = identifier(rest);
        let Some(returned) = counted_return(&lines[index..]) else {
            continue;
        };
        if function.ends_with(GETTER_SUFFIX) {
            continue;
        }
        let body = body(lines, index);
        let counter = (metrics && returned == "u64")
            || reads_counter(&body, &counters)
            || delegates_to_total(&body);
        if !counter {
            continue;
        }
        failures.push(format!("{name}:{}: `{function}` reads a counter; name it after the metric without the `kxed_<domain>_` prefix and keep `_total`, like the snapshot fields (docs/maintainers/NAMING.md section 7)", index + 1));
    }
    failures
}

/// `pub fn <x>_total(..)` 的标签参数：封闭取值的标签收公开枚举，应用命名的 guard 收 `&str`，写错的值在编译期报错，不会静默读到 0。
fn label_failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        let Some(rest) = line.trim_start().strip_prefix("pub fn ") else {
            continue;
        };
        let function = identifier(rest);
        if !function.ends_with(GETTER_SUFFIX) {
            continue;
        }
        let signature = joined(&lines[index..(index + SIGNATURE_LINES).min(lines.len())]);
        let Some(parameters) = parameters(&signature) else {
            continue;
        };
        for (parameter, kind) in parameters {
            let generic = CONVERTING.contains(&kind);
            let closed = CLOSED_LABELS.contains(&parameter) && TEXT.contains(&kind);
            if generic || closed {
                failures.push(format!("{name}:{}: `{function}` takes label `{parameter}` as `{kind}`; closed labels take the public label enum, an application-named guard takes `&str` (docs/maintainers/NAMING.md section 7)", index + 1));
            }
        }
    }
    failures
}

/// 签名里第一对圆括号中的 `名字: 类型` 参数，`self` 不算；括号没闭合时返回 `None`。
fn parameters(signature: &str) -> Option<Vec<(&str, &str)>> {
    let open = signature.find('(')?;
    let mut depth = 0usize;
    let mut close = None;
    for (position, character) in signature[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + position);
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &signature[open + 1..close?];
    let mut found = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (position, character) in inner.char_indices().chain([(inner.len(), ',')]) {
        match character {
            '<' | '(' => depth += 1,
            '>' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if let Some((parameter, kind)) = inner[start..position].split_once(':') {
                    found.push((parameter.trim(), kind.trim()));
                }
                start = position + 1;
            }
            _ => {}
        }
    }
    Some(found)
}

/// `impl Foo {` 或 `impl<T> Foo<T> {` 这样的固有 impl 的类型名；`impl Trait for Foo` 不算。
fn inherent_impl(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("impl")?;
    let rest = match rest.strip_prefix('<') {
        Some(generics) => &generics[generics.find('>')? + 1..],
        None => rest,
    };
    let rest = rest.strip_prefix(' ')?;
    (trimmed.ends_with('{') && !rest.contains(" for ")).then(|| identifier(rest))
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// 签名到 `{` 或 `;` 为止，去掉 `where` 子句后以 `-> u64` 或 `-> usize` 结尾时返回该类型。
fn counted_return(lines: &[&str]) -> Option<&'static str> {
    let signature = lines
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let end = signature.find(['{', ';']).unwrap_or(signature.len());
    let head = &signature[..end];
    let head = head.split(" where ").next().unwrap_or(head).trim_end();
    ["u64", "usize"]
        .into_iter()
        .find(|returned| head.ends_with(&format!("-> {returned}")))
}

/// 方法体只有一个表达式，去掉尾部的 `as u64` 或 `as usize` 后以对 `<x>_total(..)` 的调用收尾：读的是另一个计数 getter。
fn delegates_to_total(body: &str) -> bool {
    let (Some(open), Some(close)) = (body.find('{'), body.rfind('}')) else {
        return false;
    };
    let Some(inner) = body.get(open + 1..close) else {
        return false;
    };
    let inner = inner.trim();
    let inner = inner
        .strip_suffix(" as u64")
        .or_else(|| inner.strip_suffix(" as usize"))
        .unwrap_or(inner);
    if inner.contains(';') || !inner.ends_with(')') {
        return false;
    }
    let mut depth = 0usize;
    for (position, character) in inner.char_indices().rev() {
        match character {
            ')' => depth += 1,
            '(' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
                if depth == 0 {
                    let callee = &inner[..position];
                    let start = callee
                        .rfind(|character: char| {
                            !(character.is_ascii_alphanumeric() || character == '_')
                        })
                        .map_or(0, |at| at + 1);
                    return callee[start..].ends_with(GETTER_SUFFIX);
                }
            }
            _ => {}
        }
    }
    false
}

/// 从签名行到与它同缩进的 `}`，逐行去掉缩进后拼接，跨行的链式调用因此连成一段。
fn body(lines: &[&str], start: usize) -> String {
    let indent = indentation(lines[start]);
    let end = lines[start..]
        .iter()
        .enumerate()
        .position(|(offset, line)| {
            (offset == 0 && line.trim_end().ends_with('}'))
                || (offset > 0 && line.trim() == "}" && indentation(line) == indent)
        })
        .map_or(lines.len(), |offset| start + offset + 1);
    joined(&lines[start..end])
}

fn joined(lines: &[&str]) -> String {
    lines.iter().map(|line| line.trim()).collect()
}

/// 方法体自己不写原子，读到的每个原子（带实参的 `.load(`，无实参的是 `ArcSwap`）都是计数器。
fn reads_counter(body: &str, counters: &BTreeSet<String>) -> bool {
    let loads: Vec<String> = receivers(body, ".load(")
        .into_iter()
        .filter(|(_, after)| !after.starts_with(')'))
        .map(|(receiver, _)| receiver)
        .collect();
    !loads.is_empty()
        && loads.iter().all(|receiver| counters.contains(receiver))
        && !body.contains(INCREMENT)
        && OVERWRITES.iter().all(|write| !body.contains(write))
}

/// 本文件生产代码里经 `fetch_add` 累加、从不以 [`OVERWRITES`] 改写的原子名。
fn counters(lines: &[&str]) -> BTreeSet<String> {
    let lines: Vec<&str> = production(lines).map(|(_, line)| line).collect();
    let text = joined(&lines);
    let overwritten: BTreeSet<String> = OVERWRITES
        .iter()
        .flat_map(|write| receivers(&text, write))
        .map(|(receiver, _)| receiver)
        .collect();
    receivers(&text, INCREMENT)
        .into_iter()
        .map(|(receiver, _)| receiver)
        .filter(|receiver| !overwritten.contains(receiver))
        .collect()
}

/// 每次出现 `call` 时它的接收者名与调用之后的文本；`COUNTS[i].load(` 的接收者是 `COUNTS`。
fn receivers<'a>(text: &'a str, call: &str) -> Vec<(String, &'a str)> {
    text.match_indices(call)
        .filter_map(|(at, _)| {
            let before = strip_index(&text[..at])?;
            let start = before
                .rfind(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .map_or(0, |position| position + 1);
            let receiver = &before[start..];
            (!receiver.is_empty()).then(|| (receiver.to_owned(), &text[at + call.len()..]))
        })
        .collect()
}

/// 去掉末尾成对的 `[...]` 下标。
fn strip_index(before: &str) -> Option<&str> {
    if !before.ends_with(']') {
        return Some(before);
    }
    let mut depth = 0usize;
    for (position, character) in before.char_indices().rev() {
        match character {
            ']' => depth += 1,
            '[' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&before[..position]);
                }
            }
            _ => {}
        }
    }
    None
}
