//! 同一细节只在主参考里写一次：任意两个散文段落有 `THRESHOLD` 个以上相同的连续字符即失败。
//! 只比较散文，代码块、表格、标题与 HTML 不算；比较前去掉空白与标点，链接只留文字。

use super::markdown::{line_of, options};
use super::{patch_retirement, read, Tracked};
use anyhow::Result;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// 阈值依据见 CONTRIBUTING「文档维护」。
pub(super) const THRESHOLD: usize = 50;
/// stdagent 由 `.stdai/standards/` 渲染出的副本，源文件照常扫描。
const GENERATED: &[&str] = &["CLAUDE.md", "AGENTS.md"];
const TRANSLATIONS: &str = "docs/en/";
const OWNERS: &str = "docs/README.md#细节归属";

pub(super) fn scanned(document: &str) -> bool {
    !GENERATED.contains(&document)
        && !document.starts_with(TRANSLATIONS)
        && !patch_retirement::HISTORY
            .iter()
            .any(|history| document.starts_with(history))
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let documents = tracked
        .markdown()
        .filter(|document| scanned(document))
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(check(&documents))
}

pub(super) struct Paragraph {
    pub line: usize,
    pub text: Vec<char>,
}

/// 段落、列表项与引用块里的散文各成一段；紧凑列表的列表项没有 `Paragraph` 事件，按块边界切分。
pub(super) fn paragraphs(source: &str) -> Vec<Paragraph> {
    let mut found = Vec::new();
    let mut current: Option<Paragraph> = None;
    let mut skipped = 0usize;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(
                Tag::Heading { .. } | Tag::Table(_) | Tag::CodeBlock(_) | Tag::HtmlBlock,
            ) => {
                found.extend(current.take());
                skipped += 1;
            }
            Event::End(
                TagEnd::Heading(_) | TagEnd::Table | TagEnd::CodeBlock | TagEnd::HtmlBlock,
            ) => {
                skipped = skipped.saturating_sub(1);
            }
            Event::Start(Tag::Paragraph | Tag::Item | Tag::BlockQuote(_) | Tag::List(_))
            | Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::BlockQuote(_) | TagEnd::List(_),
            ) => {
                found.extend(current.take());
            }
            Event::Text(text) | Event::Code(text) if skipped == 0 => {
                let paragraph = current.get_or_insert_with(|| Paragraph {
                    line: line_of(source, range.start),
                    text: Vec::new(),
                });
                paragraph
                    .text
                    .extend(text.chars().filter(|character| character.is_alphanumeric()));
            }
            _ => {}
        }
    }
    found.extend(current);
    found.retain(|paragraph| paragraph.text.len() >= THRESHOLD);
    found
}

const BASE: u64 = 1_000_003;

/// 每对段落只报一次，报后出现的那段，长度取两段间最长的公共片段。
pub(super) fn check(documents: &[(String, String)]) -> Vec<String> {
    let mut units: Vec<(&str, Paragraph)> = Vec::new();
    for (document, source) in documents {
        units.extend(
            paragraphs(source)
                .into_iter()
                .map(|paragraph| (document.as_str(), paragraph)),
        );
    }
    let top = (1..THRESHOLD).fold(1u64, |power, _| power.wrapping_mul(BASE));
    let mut windows: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
    let mut pairs: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (index, (_, paragraph)) in units.iter().enumerate() {
        let text = &paragraph.text;
        let mut hash = text[..THRESHOLD].iter().fold(0u64, |hash, character| {
            hash.wrapping_mul(BASE).wrapping_add(*character as u64)
        });
        for offset in 0..=text.len() - THRESHOLD {
            if offset > 0 {
                let out = (text[offset - 1] as u64).wrapping_mul(top);
                hash = hash
                    .wrapping_sub(out)
                    .wrapping_mul(BASE)
                    .wrapping_add(text[offset + THRESHOLD - 1] as u64);
            }
            let seen = windows.entry(hash).or_default();
            for &(earlier, at) in seen.iter().filter(|(earlier, _)| *earlier != index) {
                let other = &units[earlier].1.text;
                if other[at..at + THRESHOLD] != text[offset..offset + THRESHOLD] {
                    continue;
                }
                let length = THRESHOLD
                    + other[at + THRESHOLD..]
                        .iter()
                        .zip(&text[offset + THRESHOLD..])
                        .take_while(|(left, right)| left == right)
                        .count();
                let longest = pairs.entry((earlier, index)).or_default();
                *longest = (*longest).max(length);
            }
            seen.push((index, offset));
        }
    }
    let mut found: Vec<(usize, usize, usize)> = pairs
        .into_iter()
        .map(|((earlier, later), length)| (later, earlier, length))
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(later, earlier, length)| {
            let (document, paragraph) = &units[later];
            let (owner, original) = &units[earlier];
            format!("{document}:{}: repeats {length} characters of {owner}:{}; keep the detail in its owner listed in {OWNERS} and link to it", paragraph.line, original.line)
        })
        .collect()
}
