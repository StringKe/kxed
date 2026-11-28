//! `docs/guide/` 分篇的固定写法：读者从任一篇开始都能先看到完整工程、再按验证命令跑通。
//! 编号连续、索引按序列全、首段简短、先给代码、恰好一个带 `bash exec` 的 `## 验证`、篇幅有限。

use super::markdown::{line_of, options, outline, Outline};
use super::{links, read, Tracked};
use crate::guide_check::catalog::{self, GUIDE_DIR};
use anyhow::{Context, Result};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::path::Path;

const INDEX: &str = "README.md";
const TROUBLESHOOTING: &str = "troubleshooting.md";
const NAV: &str = "examples/site/config/nav.toml";
const TUTORIAL: &str = "tutorial";
const VERIFY: &str = "验证";
const INTRO_SENTENCES: usize = 2;
const INTRO_CHARS: usize = 120;
const PARAGRAPH_CHARS: usize = 300;
const PAGE_LINES: usize = 400;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let names = tracked.files_in(GUIDE_DIR);
    let mut failures = names_and_numbers(&names);
    let (pages, numbered): (Vec<String>, bool) = match catalog::guides(tracked.files()) {
        Ok(guides) => {
            let pages = guides.into_iter().map(|guide| guide.document);
            (
                pages
                    .filter(|document| document.starts_with(GUIDE_DIR))
                    .collect(),
                true,
            )
        }
        Err(error) => {
            failures.push(format!("{error:#}"));
            (Vec::new(), false)
        }
    };
    let index = format!("{GUIDE_DIR}/{INDEX}");
    if !tracked.is_file(&index) {
        failures.push(format!(
            "{index} is missing; it lists every guide page in order"
        ));
    } else if numbered {
        let mut expected: Vec<String> = pages
            .iter()
            .filter_map(|page| page.rsplit('/').next())
            .map(str::to_owned)
            .collect();
        if tracked.is_file(NAV) {
            expected = nav_order(&read(root, NAV)?)?;
        }
        if names.iter().any(|name| name == TROUBLESHOOTING) {
            expected.push(TROUBLESHOOTING.to_owned());
        }
        failures.extend(index_order(&index, &read(root, &index)?, &expected));
    }
    for page in &pages {
        failures.extend(page_shape(page, &read(root, page)?));
    }
    if tracked.is_file(&index) {
        let mut titles = Vec::new();
        for name in &names {
            if name.ends_with(".md") && name != INDEX {
                let title = h1(&read(root, &format!("{GUIDE_DIR}/{name}"))?);
                titles.push((name.clone(), title));
            }
        }
        failures.extend(index_titles(&index, &read(root, &index)?, &titles));
    }
    Ok(failures)
}

/// 站点教程大区左栏的分篇文件名，按分组展开后的阅读顺序；索引与左栏同序，读者在两处走同一条路径。
pub(super) fn nav_order(source: &str) -> Result<Vec<String>> {
    let table: toml::Table = source.parse().context("nav.toml does not parse")?;
    let sections = table.get("section").and_then(toml::Value::as_array);
    let tutorial = sections
        .into_iter()
        .flatten()
        .find(|section| section.get("key").and_then(toml::Value::as_str) == Some(TUTORIAL));
    let groups = tutorial
        .and_then(|section| section.get("group"))
        .and_then(toml::Value::as_array);
    let prefix = format!("{GUIDE_DIR}/");
    Ok(groups
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("pages").and_then(toml::Value::as_array))
        .flatten()
        .filter_map(|page| page.get("path").and_then(toml::Value::as_str))
        .filter_map(|path| path.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect())
}

fn h1(source: &str) -> String {
    let headings = outline(source).headings;
    let first = headings.into_iter().find(|heading| heading.level == 1);
    first
        .map(|heading| heading.text.trim().to_owned())
        .unwrap_or_default()
}

/// 索引列表里指向分篇的链接文字等于该篇 H1，或 H1 冒号前的部分；排查页不进列表。
/// `titles` 是（文件名, H1）。
pub(super) fn index_titles(index: &str, source: &str, titles: &[(String, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut depth = 0usize;
    let mut link: Option<(usize, String, String)> = None;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::List(_)) => depth += 1,
            Event::End(TagEnd::List(_)) => depth = depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let target = dest_url.split('#').next().unwrap_or_default();
                let target = target.strip_prefix("./").unwrap_or(target).to_owned();
                link = Some((line_of(source, range.start), target, String::new()));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, _, words)) = link.as_mut() {
                    words.push_str(&text);
                }
            }
            Event::End(TagEnd::Link) => {
                let Some((line, target, words)) = link.take() else {
                    continue;
                };
                if depth == 0 {
                    continue;
                }
                if target == TROUBLESHOOTING {
                    failures.push(format!("{index}:{line}: {TROUBLESHOOTING} is not a numbered page; link it after the lists"));
                }
                let Some((_, title)) = titles.iter().find(|(name, _)| *name == target) else {
                    continue;
                };
                let title: &str = title;
                let short = title.split(['：', ':']).next().unwrap_or_default().trim();
                let words = words.trim();
                if words != title && words != short {
                    failures.push(format!("{index}:{line}: the listed link to {target} reads `{words}` but the page title is `{title}`; write the title or the part before its colon"));
                }
            }
            _ => {}
        }
    }
    failures
}

/// catalog 静默跳过不带编号的文件，这里把写错的文件名报出来。
pub(super) fn names_and_numbers(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| name.ends_with(".md") && *name != INDEX && *name != TROUBLESHOOTING)
        .filter(|name| !well_named(name))
        .map(|name| format!("{GUIDE_DIR}/{name}: guide pages are named NN-<topic>.md with lowercase letters, digits and hyphens"))
        .collect()
}

fn well_named(name: &str) -> bool {
    let Some(topic) = name.strip_suffix(".md").and_then(|stem| stem.get(3..)) else {
        return false;
    };
    catalog::number(name).is_some()
        && !topic.is_empty()
        && topic
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// 索引里指向本目录 Markdown 的链接按首次出现排序，必须与分篇顺序加排查页完全一致。
pub(super) fn index_order(index: &str, source: &str, expected: &[String]) -> Vec<String> {
    let mut listed: Vec<String> = Vec::new();
    for link in links::outline(source).links {
        let path = link.target.split('#').next().unwrap_or_default();
        let path = path.strip_prefix("./").unwrap_or(path);
        if path.ends_with(".md")
            && !path.contains('/')
            && path != INDEX
            && !listed.iter().any(|seen| seen == path)
        {
            listed.push(path.to_owned());
        }
    }
    if listed == expected {
        return Vec::new();
    }
    vec![format!("{index} lists [{}] but the guide pages in order are [{}]; keep its lists in sync with the tutorial group order in {NAV}", listed.join(", "), expected.join(", "))]
}

/// `demo=` 代码块逐字等于站点真正运行的源码，长度由示例决定，不占分篇的行数额度；正文与普通代码块仍受 `PAGE_LINES` 约束。
fn demo_lines(outline: &Outline) -> usize {
    outline
        .fences
        .iter()
        .filter(|fence| {
            fence
                .info
                .split([' ', ','])
                .any(|word| word.starts_with("demo="))
        })
        .map(|fence| fence.body.lines().count() + 2)
        .sum()
}

struct Paragraph {
    line: usize,
    text: String,
    /// 段落之前已出现的标题层级，用来认出 H1 之后、第一个 `##` 之前的首段。
    after: Option<usize>,
}

fn paragraphs(source: &str) -> Vec<Paragraph> {
    let mut found = Vec::new();
    let mut current: Option<Paragraph> = None;
    let mut last_heading = None;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => last_heading = Some(level as usize),
            Event::Start(Tag::Paragraph) => {
                current = Some(Paragraph {
                    line: line_of(source, range.start),
                    text: String::new(),
                    after: last_heading,
                })
            }
            Event::End(TagEnd::Paragraph) => found.extend(current.take()),
            Event::Text(text) | Event::Code(text) => {
                if let Some(paragraph) = current.as_mut() {
                    paragraph
                        .text
                        .extend(text.chars().filter(|character| !character.is_whitespace()));
                }
            }
            _ => {}
        }
    }
    found
}

fn sentences(text: &str) -> usize {
    let full = text.matches('。').count();
    full + usize::from(!text.trim_end().ends_with('。') && !text.trim().is_empty())
}

pub(super) fn page_shape(page: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let outline = outline(source);
    let lines = source.lines().count() - demo_lines(&outline);
    if lines > PAGE_LINES {
        failures.push(format!(
            "{page} has {lines} lines besides the running demos; split it so each guide page stays within {PAGE_LINES}"
        ));
    }
    let paragraphs = paragraphs(source);
    match paragraphs.first() {
        Some(intro) if intro.after == Some(1) => {
            let length = intro.text.chars().count();
            if sentences(&intro.text) > INTRO_SENTENCES || length > INTRO_CHARS {
                failures.push(format!("{page}:{}: the opening paragraph has {} sentences and {length} characters; say what this page builds in at most {INTRO_SENTENCES} sentences and {INTRO_CHARS} characters", intro.line, sentences(&intro.text)));
            }
        }
        _ => failures.push(format!("{page}: start with a `# ` title followed by one short paragraph saying what this page builds")),
    }
    for paragraph in paragraphs.iter().skip(1) {
        let length = paragraph.text.chars().count();
        if length > PARAGRAPH_CHARS {
            failures.push(format!("{page}:{}: a paragraph of {length} characters; keep prose paragraphs within {PARAGRAPH_CHARS} and link contracts instead of restating them", paragraph.line));
        }
    }
    let second = outline
        .headings
        .iter()
        .filter(|heading| heading.level == 2)
        .nth(1)
        .map_or(usize::MAX, |heading| heading.line);
    let first_code = outline
        .fences
        .iter()
        .find(|fence| fence.info.split_whitespace().next() != Some("mermaid"));
    match first_code {
        Some(fence) if fence.line < second && matches!(fence.info.split_whitespace().next(), Some("toml" | "rust")) => {}
        _ => failures.push(format!("{page}: the first code block must be the project's `Cargo.toml` or Rust source, before the second `## ` heading; a `mermaid` diagram may come before it")),
    }
    let verify: Vec<usize> = outline
        .headings
        .iter()
        .filter(|heading| heading.level == 2 && heading.text.trim() == VERIFY)
        .map(|heading| heading.line)
        .collect();
    let [start] = verify[..] else {
        failures.push(format!(
            "{page} has {} `## {VERIFY}` sections; write exactly one",
            verify.len()
        ));
        return failures;
    };
    let end = outline
        .headings
        .iter()
        .find(|heading| heading.level <= 2 && heading.line > start)
        .map_or(usize::MAX, |heading| heading.line);
    let executes = outline.fences.iter().any(|fence| {
        fence.line > start
            && fence.line < end
            && fence.info.split_whitespace().take(2).eq(["bash", "exec"])
    });
    if !executes {
        failures.push(format!("{page}:{start}: `## {VERIFY}` needs at least one ```bash exec block so guide-check runs it"));
    }
    failures
}
