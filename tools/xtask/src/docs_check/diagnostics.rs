//! 文档在「首行是」「报」之后用行内代码引用的报错原文，必须能由 `tests/ui` 的 `.stderr` 快照或 Rust 源码的某一行产生：
//! 宏与启动期报错改了措辞而文档没跟上时，读者照原文搜不到真实输出。源码里的 `{..}` 格式参数可对应文档里的任意具体值，
//! 文档里的 `<path>` 占位符与 `...` 省略号把引文切成几段，各段分别核对。

use super::{Tracked, read};
use anyhow::Result;
use pulldown_cmark::{Event, Parser};
use std::path::Path;

const LEADS: &[&str] = &["首行是", "报"];
const HOLE: char = '\0';
const ELLIPSES: &[&str] = &["...", "…"];

/// 每行一条：`.stderr` 快照与 Rust 源码，`\"` 与 `\\` 还原成输出里的字符，`{..}` 格式参数换成 [`HOLE`]。
pub(super) fn haystack(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for path in tracked
        .files()
        .filter(|path| is_snapshot(path) || path.ends_with(".rs"))
    {
        lines.extend(read(root, path)?.lines().map(normalize));
    }
    Ok(lines)
}

fn is_snapshot(path: &str) -> bool {
    path.ends_with(".stderr") && path.contains("/tests/ui/")
}

pub(super) fn normalize(line: &str) -> String {
    let line = line.replace("\\\"", "\"").replace("\\\\", "\\");
    let mut normalized = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while let Some(open) = rest.find('{') {
        normalized.push_str(&rest[..open]);
        match rest[open + 1..].find('}') {
            Some(close) if !rest[open + 1..open + 1 + close].contains(['{', ' ']) => {
                normalized.push(HOLE);
                rest = &rest[open + close + 2..];
            }
            _ => {
                normalized.push('{');
                rest = &rest[open + 1..];
            }
        }
    }
    normalized.push_str(rest);
    normalized
}

pub(super) fn check(document: &str, source: &str, haystack: &[String]) -> Vec<String> {
    quoted(source)
        .into_iter()
        .filter(|(_, text)| !produced(text, haystack))
        .map(|(line, text)| format!("{document}:{line}: the quoted error `{text}` is produced by no tests/ui snapshot or Rust source line"))
        .collect()
}

fn produced(text: &str, haystack: &[String]) -> bool {
    fragments(text).all(|fragment| haystack.iter().any(|line| contains(line, &fragment)))
}

/// 紧跟在引导词之后的行内代码与它的行号。
fn quoted(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut previous = String::new();
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Code(code) => {
                if LEADS.iter().any(|word| previous.trim_end().ends_with(word)) {
                    found.push((
                        super::markdown::line_of(source, range.start),
                        code.to_string(),
                    ));
                }
                previous.clear();
            }
            Event::Text(text) => previous = text.to_string(),
            _ => previous.clear(),
        }
    }
    found
}

/// 去掉 `<...>` 占位符与省略号后的各段原文。
fn fragments(text: &str) -> impl Iterator<Item = String> {
    let mut text = text.to_owned();
    for ellipsis in ELLIPSES {
        text = text.replace(ellipsis, "<>");
    }
    let mut pieces = Vec::new();
    let mut rest = text.as_str();
    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        pieces.push(rest[..open].to_owned());
        rest = &rest[open + close + 1..];
    }
    pieces.push(rest.to_owned());
    pieces
        .into_iter()
        .map(|piece| piece.trim().to_owned())
        .filter(|piece| !piece.is_empty())
}

/// `line` 的某一段能逐字符拼出 `fragment`，其中 [`HOLE`] 对应至少一个字符；片段可以从一个 HOLE 的中间开始。
fn contains(line: &str, fragment: &str) -> bool {
    if !line.contains(HOLE) {
        return line.contains(fragment);
    }
    let line: Vec<char> = line.chars().collect();
    let fragment: Vec<char> = fragment.chars().collect();
    (0..line.len())
        .filter(|&start| line[start] == HOLE || line[start] == fragment[0])
        .any(|start| matches(&line[start..], &fragment))
}

/// `reached[at]` 是拼到 `fragment[..at]` 时逐字对上的最多字符数；至少一半字符要逐字对上，
/// 否则一个格式参数就能吞下任意引文。
fn matches(line: &[char], fragment: &[char]) -> bool {
    let end = fragment.len();
    let mut reached: Vec<Option<usize>> = vec![None; end + 1];
    reached[0] = Some(0);
    for &expected in line {
        let mut next: Vec<Option<usize>> = vec![None; end + 1];
        for at in 0..end {
            let Some(literal) = reached[at] else {
                continue;
            };
            if expected == HOLE {
                for slot in &mut next[at + 1..] {
                    *slot = (*slot).max(Some(literal));
                }
            } else if fragment[at] == expected {
                next[at + 1] = next[at + 1].max(Some(literal + 1));
            }
        }
        if next[end].is_some_and(|literal| literal * 2 >= end) {
            return true;
        }
        reached = next;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(source: &str) -> Vec<String> {
        source.lines().map(normalize).collect()
    }

    #[test]
    fn a_quote_after_a_lead_word_must_match_a_snapshot() {
        let document = "失败时报 `duplicate #[audit] argument`，首行是 `` `E2` does not implement `CallFailure` ``。普通 `code` 不核对。\n";
        let failures = check(
            "README.md",
            document,
            &lines("error: duplicate #[audit] argument `id`\n"),
        );
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(
            failures[0].contains("`E2` does not implement"),
            "{failures:?}"
        );
    }

    #[test]
    fn format_arguments_stand_for_concrete_values_in_the_document() {
        let haystack = lines(
            r#"    message = "`{Self}` does not implement `CallFailure`, so its failure class is unknown","#,
        );
        let document =
            "首行是 `` `E2` does not implement `CallFailure`, so its failure class is unknown ``\n";
        assert!(check("README.md", document, &haystack).is_empty());
        let haystack = lines(r#"format!("{key} must be at least 32 bytes")"#);
        assert!(
            check(
                "A.md",
                "报 `fabric.psk must be at least 32 bytes`\n",
                &haystack
            )
            .is_empty()
        );
        assert_eq!(
            check(
                "A.md",
                "报 `fabric.psk must be at most 32 bytes`\n",
                &haystack
            )
            .len(),
            1
        );
    }

    #[test]
    fn placeholders_ellipses_and_escapes_split_the_quote() {
        let haystack =
            lines(r#"format!("Fly account page {path} requires identity: remove \"x\" now")"#);
        let document =
            "启动失败，报 `Fly account page <path> requires identity: remove \"x\" ...`\n";
        assert!(check("FLY.md", document, &haystack).is_empty());
    }
}
