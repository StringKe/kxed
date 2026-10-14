use super::slug::Slugger;
use super::{join, Tracked};
use anyhow::{Context, Result};
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub struct Outline {
    pub anchors: BTreeSet<String>,
    pub links: Vec<Link>,
}

pub struct Link {
    pub line: usize,
    pub target: String,
}

/// 只收集 Markdown 解析器认定的链接，代码块与行内代码里的 `[x](y)` 不算。
pub fn outline(source: &str) -> Outline {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut slugger = Slugger::default();
    let mut anchors = BTreeSet::new();
    let mut links = Vec::new();
    let mut heading: Option<String> = None;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { .. }) => heading = Some(String::new()),
            Event::End(TagEnd::Heading(_)) => {
                if let Some(text) = heading.take() {
                    anchors.insert(slugger.anchor(&text));
                }
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = heading.as_mut() {
                    heading.push_str(&text);
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => anchors.extend(html_ids(&html)),
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                links.push(Link {
                    line: source[..range.start].matches('\n').count() + 1,
                    target: dest_url.to_string(),
                });
            }
            _ => {}
        }
    }
    Outline { anchors, links }
}

pub(super) fn html_ids(html: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for attribute in ["id=", "name="] {
        let mut rest = html;
        while let Some(at) = rest.find(attribute) {
            let attribute_start = rest[..at].chars().last().is_some_and(char::is_whitespace);
            let value = &rest[at + attribute.len()..];
            rest = value;
            let Some(quote) = value
                .chars()
                .next()
                .filter(|quote| matches!(quote, '"' | '\''))
            else {
                continue;
            };
            if let (true, Some(end)) = (attribute_start, value[1..].find(quote)) {
                ids.push(value[1..1 + end].to_string());
            }
        }
    }
    ids
}

/// 每个目标文件只解析一次标题锚点。
#[derive(Default)]
pub struct Anchors {
    cache: HashMap<String, BTreeSet<String>>,
}

impl Anchors {
    fn of(&mut self, root: &Path, document: &str) -> Result<&BTreeSet<String>> {
        if !self.cache.contains_key(document) {
            let source = std::fs::read_to_string(root.join(document))
                .with_context(|| format!("could not read {document}"))?;
            self.cache
                .insert(document.to_string(), outline(&source).anchors);
        }
        Ok(&self.cache[document])
    }

    pub fn contains(&mut self, root: &Path, document: &str, anchor: &str) -> Result<bool> {
        Ok(self.of(root, document)?.contains(anchor))
    }
}

pub fn check(
    root: &Path,
    document: &str,
    source: &str,
    tracked: &Tracked,
    anchors: &mut Anchors,
) -> Result<Vec<String>> {
    let outline = outline(source);
    let base = document.rsplit_once('/').map_or("", |(dir, _)| dir);
    anchors
        .cache
        .entry(document.to_string())
        .or_insert_with(|| outline.anchors.clone());
    let mut failures = Vec::new();
    for link in &outline.links {
        if let Some(problem) = resolve(root, base, document, &link.target, tracked, anchors)? {
            failures.push(format!("{document}:{}: {problem}", link.line));
        }
    }
    Ok(failures)
}

fn is_external(target: &str) -> bool {
    target.contains("://") || target.starts_with("mailto:") || target.starts_with("tel:")
}

fn resolve(
    root: &Path,
    base: &str,
    document: &str,
    target: &str,
    tracked: &Tracked,
    anchors: &mut Anchors,
) -> Result<Option<String>> {
    let target = target.trim();
    if target.is_empty() || is_external(target) {
        return Ok(None);
    }
    let decoded = percent_decode_str(target).decode_utf8_lossy();
    let (path, fragment) = match decoded.split_once('#') {
        Some((path, fragment)) => (path, fragment),
        None => (&*decoded, ""),
    };
    let path = path.split('?').next().unwrap_or_default();
    let resolved = if path.is_empty() {
        Some(document.to_string())
    } else if let Some(absolute) = path.strip_prefix('/') {
        join("", absolute)
    } else {
        join(base, path)
    };
    let Some(resolved) = resolved else {
        return Ok(Some(format!(
            "links to {target}, which leaves the repository"
        )));
    };
    let is_file = tracked.is_file(&resolved);
    if !is_file && !tracked.is_dir(&resolved) {
        return Ok(Some(format!(
            "links to {target} but {resolved} does not exist"
        )));
    }
    if fragment.is_empty() || !is_file || !resolved.ends_with(".md") {
        return Ok(None);
    }
    if anchors.of(root, &resolved)?.contains(fragment) {
        return Ok(None);
    }
    Ok(Some(format!(
        "links to {target} but {resolved} has no heading or id `{fragment}`"
    )))
}
