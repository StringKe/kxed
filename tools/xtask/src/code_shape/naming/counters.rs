//! 读一个计数器的公开 getter 与快照字段同形：取指标名去掉 `kxed_<域>_` 后的词并保留 `_total`（`docs/NAMING.md` 第 7 节）。
//! `impl <X>Metrics` 块里返回 `u64` 的 `pub fn` 都读计数器；其他固有 impl 里返回 `u64`、方法体只读同文件里仅经 `fetch_add` 累加的原子的 `pub fn` 同样是计数 getter。
//! gauge 返回 `usize` 或 `bool`，或经 `store`、`swap`、`fetch_sub` 改写；trait impl 不看。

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
/// 原子上除累加以外的写入；被这样写过的是 gauge、高水位或版本号，不是计数器。
const OVERWRITES: &[&str] = &[
    ".store(",
    ".swap(",
    ".fetch_sub(",
    ".fetch_max(",
    ".fetch_min(",
    ".fetch_update(",
    ".compare_exchange",
];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let counters = counters(lines);
    let mut failures = Vec::new();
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
        if function.ends_with(GETTER_SUFFIX) || !returns_u64(&lines[index..]) {
            continue;
        }
        if !metrics && !reads_counter(&body(lines, index), &counters) {
            continue;
        }
        failures.push(format!("{name}:{}: `{function}` reads a counter; name it after the metric without the `kxed_<domain>_` prefix and keep `_total`, like the snapshot fields (docs/NAMING.md section 7)", index + 1));
    }
    failures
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

/// 签名到 `{` 或 `;` 为止，去掉 `where` 子句后以 `-> u64` 结尾。
fn returns_u64(lines: &[&str]) -> bool {
    let signature = lines
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let end = signature.find(['{', ';']).unwrap_or(signature.len());
    let head = &signature[..end];
    let head = head.split(" where ").next().unwrap_or(head);
    head.trim_end().ends_with("-> u64")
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
