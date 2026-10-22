//! 合同文档与各目录 README 的单个段落有上限：一段里写进十几条规则时，读者找不到要的那一条，别的文档也没法只链接其中一条。
//! 段落与列表项数字母、数字与汉字，行内代码计入：合同文本大半是行内代码，不计就管不住千字段落。
//! 表格单元只数散文，单元里的行内代码是别的规则逐名核对的清单；链接地址、代码块与标题都不计。术语表另按整行源码字符数限制，条目只留定义和主文档链接。

use super::changelog_names::GLOSSARY;
use super::markdown::{line_of, options};
use super::{patch_markers, patch_retirement, read, Tracked};
use anyhow::Result;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::path::Path;

/// 依据见 CONTRIBUTING「文档维护」。
pub(super) const LIMIT: usize = 600;
/// 单元只能写成一行，装得下一条规则的条件与结论即可，更长的说明移到表后。
pub(super) const CELL_LIMIT: usize = 350;
const DOCS: &str = "docs/";
/// 不在 `docs/` 直接子级、同样承载合同或入口的文档：根文档与英文版入口；英文教程分篇走 guide_pages 的上限。
const ROOT_CONTRACTS: &[&str] = &[
    "SECURITY.md",
    "CONTRIBUTING.md",
    "README.md",
    "docs/en/README.md",
    "docs/en/MODEL.md",
];
const README: &str = "README.md";
/// 这些目录下每一层的 README 都在使用者的走读路径上。
const README_ROOTS: &[&str] = &["deploy/", "examples/", "crates/", "fuzz/"];
/// capability 与 plugin 把存储协议、同步合同写在 README 旁边的 Markdown 里，整个目录都按合同计。
const CONTRACT_ROOTS: &[&str] = &["capabilities/", "plugins/"];

/// `docs/` 的直接子文档、根合同、capability 与 plugin 的全部文档和各目录 README；教程分篇另有更严的上限，历史记录不改写。
pub(super) fn applies(document: &str) -> bool {
    if ROOT_CONTRACTS.contains(&document) || document == patch_markers::README {
        return true;
    }
    if CONTRACT_ROOTS.iter().any(|root| document.starts_with(root)) {
        return true;
    }
    if README_ROOTS.iter().any(|root| document.starts_with(root)) {
        return document.rsplit('/').next() == Some(README);
    }
    let direct = document
        .strip_prefix(DOCS)
        .is_some_and(|name| !name.contains('/'));
    direct
        && !patch_retirement::HISTORY
            .iter()
            .any(|history| document.starts_with(history))
}

struct Unit {
    line: usize,
    length: usize,
    cell: bool,
}

/// 段落、列表项、引用块与表格单元各成一个单位；紧凑列表的列表项没有 `Paragraph` 事件，按块边界切分。
fn units(source: &str) -> Vec<Unit> {
    let mut found = Vec::new();
    let mut current: Option<Unit> = None;
    let mut skipped = 0usize;
    let mut cell = false;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        let counted = match event {
            Event::Start(Tag::Heading { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock) => {
                found.extend(current.take());
                skipped += 1;
                continue;
            }
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock) => {
                skipped = skipped.saturating_sub(1);
                continue;
            }
            Event::Start(Tag::TableCell) => {
                found.extend(current.take());
                cell = true;
                continue;
            }
            Event::End(TagEnd::TableCell) => {
                found.extend(current.take());
                cell = false;
                continue;
            }
            Event::Start(
                Tag::Paragraph | Tag::Item | Tag::BlockQuote(_) | Tag::List(_) | Tag::Table(_),
            )
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::BlockQuote(_)
                | TagEnd::List(_)
                | TagEnd::Table,
            ) => {
                found.extend(current.take());
                continue;
            }
            Event::Text(text) if skipped == 0 => text,
            Event::Code(code) if skipped == 0 && !cell => code,
            _ => continue,
        };
        let unit = current.get_or_insert_with(|| Unit {
            line: line_of(source, range.start),
            length: 0,
            cell,
        });
        unit.length += counted
            .chars()
            .filter(|character| character.is_alphanumeric())
            .count();
    }
    found.extend(current);
    found
}

/// 表格行源码的字符数（标点、行内代码与链接地址都计入）与行号。
fn rows(source: &str) -> Vec<(usize, usize)> {
    Parser::new_ext(source, options())
        .into_offset_iter()
        .filter(|(event, _)| matches!(event, Event::Start(Tag::TableRow)))
        .map(|(_, range)| {
            (
                line_of(source, range.start),
                source[range].trim_end().chars().count(),
            )
        })
        .collect()
}

pub(super) fn check(document: &str, source: &str) -> Vec<String> {
    let glossary_rows = (document == GLOSSARY)
        .then(|| rows(source))
        .into_iter()
        .flatten()
        .filter(|(_, length)| *length > LIMIT)
        .map(|(line, length)| format!("{document}:{line}: a glossary row of {length} characters, link targets included; keep rows within {LIMIT} by leaving signatures, status codes and flows to the linked document"));
    units(source)
        .into_iter()
        .filter_map(|unit| {
            let Unit { line, length, cell } = unit;
            if cell {
                (length > CELL_LIMIT).then(|| format!("{document}:{line}: a table cell with {length} characters of prose; keep cells within {CELL_LIMIT} by moving the detail below the table"))
            } else {
                (length > LIMIT).then(|| format!("{document}:{line}: a paragraph of {length} characters, inline code included; keep paragraphs within {LIMIT} by splitting it into list items, a table or shorter paragraphs"))
            }
        })
        .chain(glossary_rows)
        .collect()
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for document in tracked.markdown().filter(|document| applies(document)) {
        failures.extend(check(document, &read(root, document)?));
    }
    Ok(failures)
}
