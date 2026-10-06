//! 英文版只翻译散文：标题层级与编号、代码块的个数、info string 与去掉整行注释后的内容都必须与中文版相同，
//! 中文版改了代码而英文版没跟上时在这里失败。

use super::markdown::{outline, Fence};
use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

/// （中文原文, 英文译文）。
pub const PAIRS: &[(&str, &str)] = &[
    ("README.md", "docs/en/README.md"),
    ("docs/GUIDE.md", "docs/en/GUIDE.md"),
    ("docs/MODEL.md", "docs/en/MODEL.md"),
];

pub fn check(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for (original, translation) in PAIRS {
        if !tracked.is_file(original) {
            continue;
        }
        if !tracked.is_file(translation) {
            failures.push(format!(
                "{translation} is missing; it is the English translation of {original}"
            ));
            continue;
        }
        failures.extend(compare(
            original,
            &read(root, original)?,
            translation,
            &read(root, translation)?,
        ));
    }
    Ok(failures)
}

pub fn compare(original: &str, source: &str, translation: &str, english: &str) -> Vec<String> {
    let (source, english) = (outline(source), outline(english));
    let mut failures = Vec::new();
    if source.headings.len() != english.headings.len() {
        failures.push(format!(
            "{translation} has {} headings but {original} has {}",
            english.headings.len(),
            source.headings.len()
        ));
    }
    for (zh, en) in source.headings.iter().zip(&english.headings) {
        if zh.level != en.level || number(&zh.text) != number(&en.text) {
            failures.push(format!("{translation}:{}: heading `{}` does not match {original}:{} `{}` in level or number", en.line, en.text, zh.line, zh.text));
            break;
        }
    }
    if source.fences.len() != english.fences.len() {
        failures.push(format!(
            "{translation} has {} code blocks but {original} has {}",
            english.fences.len(),
            source.fences.len()
        ));
    }
    for (zh, en) in source.fences.iter().zip(&english.fences) {
        if zh.info != en.info {
            failures.push(format!(
                "{translation}:{}: code block info `{}` differs from {original}:{} `{}`",
                en.line, en.info, zh.line, zh.info
            ));
        } else if code(zh) != code(en) {
            failures.push(format!("{translation}:{}: code block differs from {original}:{} after removing comment lines", en.line, zh.line));
        }
    }
    failures
}

/// 标题开头的编号，例如 `3.8`、`13.`；没有编号时为空。
fn number(heading: &str) -> &str {
    let end = heading
        .find(|character: char| !(character.is_ascii_digit() || character == '.'))
        .unwrap_or(heading.len());
    &heading[..end]
}

/// 去掉整行注释：Rust 与 TypeScript 去 `//` 行，shell、TOML 与 YAML 去 `#` 行但保留 `#[` 与 `#!`。
fn code(fence: &Fence) -> String {
    let language = fence.info.split([' ', ',']).next().unwrap_or_default();
    let slash = matches!(
        language,
        "rust" | "rs" | "ts" | "typescript" | "js" | "javascript" | "tsx" | "jsx"
    );
    let hash = matches!(
        language,
        "bash"
            | "sh"
            | "shell"
            | "zsh"
            | "console"
            | "toml"
            | "yaml"
            | "yml"
            | "dockerfile"
            | "Dockerfile"
    );
    fence
        .body
        .split_inclusive('\n')
        .filter(|line| {
            let line = line.trim_start();
            !(slash && line.starts_with("//")
                || hash
                    && line.starts_with('#')
                    && !line.starts_with("#[")
                    && !line.starts_with("#!"))
        })
        .collect()
}
