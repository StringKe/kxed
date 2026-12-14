//! 跨文档的「第 N 节」引用要能核对：链到文件的引用写成带标题锚点的链接，章节改名或删除由链接检查报出；
//! 纯文本引用核对目标文件里是否有对应节号的标题。

use super::markdown::{self, line_of, options};
use super::{join, Tracked};
use anyhow::{Context, Result};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// 链接与节号之间允许出现的连接字符。
const JOINERS: &[char] = &[' ', '，', ',', '的', ';', '；'];

pub(super) fn check(document: &str, source: &str, sections: &mut Sections) -> Result<Vec<String>> {
    let mut failures = linked(document, source);
    for (line, name, number) in plain(source) {
        let Some(target) = sections.resolve(document, &name) else {
            continue;
        };
        if !sections.numbers(&target)?.contains(&number) {
            failures.push(format!("{document}:{line}: {name} 第 {number} 节 refers to {target}, which has no heading numbered {number}; fix the number or link the heading anchor"));
        }
    }
    Ok(failures)
}

fn linked(document: &str, source: &str) -> Vec<String> {
    Parser::new_ext(source, options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Link { dest_url, .. }) if is_bare_document(&dest_url) => {
                let after = source[range.end..].trim_start_matches(JOINERS);
                let after = after.strip_prefix("its ").unwrap_or(after);
                let number = section_number(after)?;
                Some((line_of(source, range.start), dest_url.to_string(), number))
            }
            _ => None,
        })
        .map(|(line, target, number)| format!("{document}:{line}: the reference to section {number} links {target} without its heading anchor; write [.. 第 {number} 节]({target}#<anchor>)"))
        .collect()
}

fn is_bare_document(target: &str) -> bool {
    target.ends_with(".md") && !target.contains('#') && !target.contains("://")
}

/// 「第 7.10 节」或英文版的「section 7.10」里的节号。
fn section_number(text: &str) -> Option<String> {
    let (rest, suffix) = match text.strip_prefix("第") {
        Some(rest) => (rest.trim_start(), Some("节")),
        None => (text.strip_prefix("section ")?, None),
    };
    let number = leading_number(rest)?;
    let tail = rest[number.len()..].trim_start();
    match suffix {
        Some(suffix) if !tail.starts_with(suffix) => None,
        _ => Some(number),
    }
}

fn leading_number(text: &str) -> Option<String> {
    let number: String = text
        .chars()
        .take_while(|character| character.is_ascii_digit() || *character == '.')
        .collect();
    let number = number.trim_end_matches('.');
    number
        .starts_with(|character: char| character.is_ascii_digit())
        .then(|| number.to_owned())
}

/// 链接与代码块之外、紧跟在文档名后的节号：`SPEC 第 2 节`、`` `benchmark/docs/BENCH.md` 第 3.5 节 ``、`SPEC section 7.5`。
fn plain(source: &str) -> Vec<(usize, String, String)> {
    let mut text = String::new();
    let mut origins: Vec<(usize, usize)> = Vec::new();
    let mut links = 0usize;
    let mut code_block = false;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { .. }) => links += 1,
            Event::End(TagEnd::Link) => links = links.saturating_sub(1),
            Event::Start(Tag::CodeBlock(_)) => code_block = true,
            Event::End(TagEnd::CodeBlock) => code_block = false,
            Event::Text(fragment) | Event::Code(fragment) if links == 0 && !code_block => {
                origins.push((text.len(), range.start));
                text.push_str(&fragment);
                continue;
            }
            Event::SoftBreak | Event::HardBreak => {
                text.push(' ');
                continue;
            }
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
            | Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough) => continue,
            _ => {}
        }
        text.push('\n');
    }
    let mut found = Vec::new();
    for (at, _) in text.char_indices() {
        let rest = &text[at..];
        let english = rest.starts_with("section ") && text[..at].ends_with(' ');
        if !rest.starts_with("第") && !english {
            continue;
        }
        let Some(number) = section_number(rest) else {
            continue;
        };
        let name = document_name(text[..at].trim_end_matches([' ', '的']));
        if name.is_empty() || !is_document_name(name) {
            continue;
        }
        let origin = origins.iter().rev().find(|(offset, _)| *offset <= at);
        let line = origin.map_or(1, |(_, start)| line_of(source, *start));
        found.push((line, name.to_owned(), number));
    }
    found
}

fn document_name(before: &str) -> &str {
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, character)| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '/' | '_' | '-')
        })
        .last()
        .map_or(before.len(), |(index, _)| index);
    &before[start..]
}

/// `.md` 结尾的路径，或 `SPEC`、`LIVECELL-COMPONENT` 这类全大写的文档简称。
fn is_document_name(name: &str) -> bool {
    if name.ends_with(".md") {
        return true;
    }
    name.len() >= 2
        && name.starts_with(|character: char| character.is_ascii_uppercase())
        && name.chars().all(|character| {
            character.is_ascii_uppercase()
                || character.is_ascii_digit()
                || matches!(character, '-' | '_')
        })
}

/// 目标文档的节号集合，每篇只解析一次。
pub(super) struct Sections {
    root: PathBuf,
    files: BTreeSet<String>,
    cache: HashMap<String, BTreeSet<String>>,
}

impl Sections {
    pub(super) fn new(root: &Path, tracked: &Tracked) -> Self {
        Self {
            root: root.to_path_buf(),
            files: tracked.markdown().map(str::to_owned).collect(),
            cache: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn preloaded(documents: &[(&str, &str)]) -> Self {
        Self {
            root: PathBuf::new(),
            files: documents
                .iter()
                .map(|(path, _)| (*path).to_owned())
                .collect(),
            cache: documents
                .iter()
                .map(|(path, source)| ((*path).to_owned(), numbers(source)))
                .collect(),
        }
    }

    /// 带 `/` 的名字先按仓库根解析；简称依次试 `docs/`、引用文档所在目录、仓库根，最后是唯一的模块 `docs/` 同名文件。
    fn resolve(&self, document: &str, name: &str) -> Option<String> {
        self.direct(document, name).or_else(|| self.module(name))
    }

    fn module(&self, name: &str) -> Option<String> {
        if name.contains('/') {
            return None;
        }
        let suffix = match name.ends_with(".md") {
            true => format!("/docs/{name}"),
            false => format!("/docs/{name}.md"),
        };
        let mut found = self.files.iter().filter(|file| file.ends_with(&suffix));
        let first = found.next()?;
        found.next().is_none().then(|| first.clone())
    }

    fn direct(&self, document: &str, name: &str) -> Option<String> {
        let file = match name.ends_with(".md") {
            true => name.to_owned(),
            false => format!("{name}.md"),
        };
        let base = document.rsplit_once('/').map_or("", |(dir, _)| dir);
        let candidates = match file.contains('/') {
            true => vec![join("", &file), join(base, &file)],
            false => [
                Some(format!("docs/{file}")),
                join(base, &file),
                Some(file.clone()),
            ]
            .into_iter()
            .chain(
                super::doc_index::SECTIONS
                    .iter()
                    .map(|section| Some(format!("docs/{section}/{file}"))),
            )
            .collect(),
        };
        candidates
            .into_iter()
            .flatten()
            .find(|candidate| self.files.contains(candidate))
    }

    fn numbers(&mut self, document: &str) -> Result<&BTreeSet<String>> {
        if !self.cache.contains_key(document) {
            let source = std::fs::read_to_string(self.root.join(document))
                .with_context(|| format!("could not read {document}"))?;
            self.cache.insert(document.to_owned(), numbers(&source));
        }
        Ok(&self.cache[document])
    }
}

/// `## 3. App 组合根` 与 `### 3.10 perf-smoke` 的节号。
fn numbers(source: &str) -> BTreeSet<String> {
    markdown::outline(source)
        .headings
        .iter()
        .filter_map(|heading| {
            let number = leading_number(&heading.text)?;
            let tail = heading.text[number.len()..].trim_start_matches('.');
            (tail.is_empty() || tail.starts_with(' ')).then_some(number)
        })
        .collect()
}
