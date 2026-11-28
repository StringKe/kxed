//! 官网发布的文档（nav.toml 收录的页面、根 README 与各示例 README）面向读者直述 kxed 自己的能力，不借别的框架作对照；
//! 图用 mermaid，不手画 ASCII 连线，因为官网与 GitHub 都能渲染 mermaid，等宽字体下的字符画换字体就错位。

use super::markdown::outline;
use super::{read, Tracked};
use anyhow::{Context, Result};
use std::path::Path;

const NAV: &str = "examples/site/config/nav.toml";
const ROOT_README: &str = "README.md";
/// 借鉴对照用的外部框架名，按词边界、大小写不敏感匹配。
const FRAMEWORKS: &[&str] = &[
    "Laravel",
    "Filament",
    "Livewire",
    "Rails",
    "Django",
    "Phoenix",
    "LiveView",
    "Flux UI",
    "Mantine",
    "Ant Design",
    "antd",
    "Element UI",
    "Element Plus",
    "vue-element-admin",
    "socket.io",
    "Sidekiq",
    "Horizon",
    "Oban",
    "tRPC",
    "NestJS",
];
/// 整行只有这些字符，是连线图的竖线与箭头。
const LONE_LINES: &[&str] = &["|", "v", "^"];
/// 出现在行内的方框边与横向箭头。
const BOX_PARTS: &[&str] = &["+->", "--+"];
/// 用 ASCII 字符画的树枝，Unicode 目录树（├ └ │）不在此列。
const TREE_BRANCHES: &[&str] = &["|-- ", "`-- ", "+-- "];

/// nav.toml 里全部页面的 `path`，按出现顺序。
pub(super) fn nav_pages(source: &str) -> Result<Vec<String>> {
    let table: toml::Table = source.parse().context("nav.toml does not parse")?;
    let mut pages = Vec::new();
    for section in table
        .get("section")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        for group in section
            .get("group")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
        {
            for page in group
                .get("pages")
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
            {
                pages.extend(
                    page.get("path")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned),
                );
            }
        }
    }
    Ok(pages)
}

/// 官网把 `examples/<name>/README.md` 逐个发布成示例页，与 nav.toml 里的页面同受检查。
pub(super) fn is_example_readme(path: &str) -> bool {
    path.strip_prefix("examples/")
        .and_then(|rest| rest.strip_suffix("/README.md"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// 小写 `horizon` 是 `tasks.scheduled.horizon` 与调度窗口的自有用词，只有专有名词写法才是外部框架。
const EXACT_CASE: &[&str] = &["Horizon"];

/// 返回行里命中的第一个框架名（按清单里的写法）。
fn framework_in(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    FRAMEWORKS.iter().copied().find(|name| {
        let (text, needle) = if EXACT_CASE.contains(name) {
            (line, (*name).to_owned())
        } else {
            (lower.as_str(), name.to_ascii_lowercase())
        };
        let bytes = text.as_bytes();
        text.match_indices(&needle).any(|(start, found)| {
            let before = start.checked_sub(1).map(|index| bytes[index]);
            let after = bytes.get(start + found.len()).copied();
            !before.is_some_and(is_word_byte) && !after.is_some_and(is_word_byte)
        })
    })
}

pub(super) fn borrowed_names(document: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if let Some(name) = framework_in(line) {
            failures.push(format!("{}:{}: published documents state kxed's own behavior directly; remove the comparison with {name}", document, index + 1));
        }
    }
    failures
}

/// 没有语言标记或标成 `text` 的块才是散文式字符画；`console`、`bash` 的输出与目录树不在此列。
fn is_plain(info: &str) -> bool {
    let first = info
        .split([',', ' ', '\t'])
        .next()
        .unwrap_or_default()
        .trim();
    first.is_empty() || first.eq_ignore_ascii_case("text")
}

/// 一行里串起两段以上的箭头（`a -> b -> c`）；`<->` 是一个双向箭头，先折成单个记号。
fn is_arrow_chain(line: &str) -> bool {
    let folded = line.replace("<->", "@");
    folded.matches("->").count() + folded.matches("<-").count() >= 2
}

fn draws_connector(line: &str) -> bool {
    let trimmed = line.trim();
    LONE_LINES.contains(&trimmed)
        || BOX_PARTS.iter().any(|part| trimmed.contains(part))
        || TREE_BRANCHES.iter().any(|part| trimmed.starts_with(part))
        || is_arrow_chain(trimmed)
}

pub(super) fn ascii_diagrams(document: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for fence in outline(source).fences {
        if !is_plain(&fence.info) {
            continue;
        }
        for (offset, line) in fence.body.lines().enumerate() {
            if draws_connector(line) {
                let number = fence.line + offset + 1;
                failures.push(format!("{document}:{number}: an ASCII connector line in a plain code block; draw the diagram as a ```mermaid block"));
            }
        }
    }
    failures
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut pages = Vec::new();
    if tracked.is_file(NAV) {
        pages = nav_pages(&read(root, NAV)?)?;
    }
    if tracked.is_file(ROOT_README) {
        pages.push(ROOT_README.to_owned());
    }
    pages.extend(
        tracked
            .files()
            .filter(|path| is_example_readme(path))
            .map(str::to_owned),
    );
    let mut failures = Vec::new();
    for page in pages.iter().filter(|page| tracked.is_file(page)) {
        let source = read(root, page)?;
        failures.extend(borrowed_names(page, &source));
        failures.extend(ascii_diagrams(page, &source));
    }
    Ok(failures)
}
