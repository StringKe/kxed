//! 文档里写错的 feature 名会让读者照抄后构建失败，这里只认两种明确的引用：正文里「反引号列表后接
//! feature(s)」，以及 toml 代码块中依赖的 `features = [..]`；有效集合取 `cargo metadata` 里全部 package 的
//! feature 名与 package 名。

use super::patches::line_of;
use crate::support;
use anyhow::Result;
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;
use std::path::Path;

const SEPARATORS: &[&str] = &["、", ",", "，", "/", "或", "和", "与", "or", "and"];

pub(super) fn known(root: &Path) -> Result<BTreeSet<String>> {
    let metadata = support::metadata(root, None)?;
    let mut names = BTreeSet::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        if let Some(name) = package["name"].as_str() {
            names.insert(name.to_owned());
        }
        if let Some(features) = package["features"].as_object() {
            names.extend(features.keys().cloned());
        }
    }
    Ok(names)
}

pub(super) fn check(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    references(source)
        .into_iter()
        .filter(|(_, name)| !exists(name, known))
        .map(|(line, name)| format!("{path}:{line}: unknown feature {name}"))
        .collect()
}

/// `seaorm-*` 这类简写至少要匹配一个真实 feature。
fn exists(name: &str, known: &BTreeSet<String>) -> bool {
    match name.split_once('*') {
        Some((prefix, suffix)) => known.iter().any(|feature| {
            feature.len() > prefix.len() + suffix.len()
                && feature.starts_with(prefix)
                && feature.ends_with(suffix)
        }),
        None => known.contains(name),
    }
}

fn references(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut run: Vec<(usize, String)> = Vec::new();
    let mut fence: Option<(usize, String)> = None;
    for (event, range) in
        Parser::new_ext(source, pulldown_cmark::Options::ENABLE_TABLES).into_offset_iter()
    {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                run.clear();
                if info.split([' ', ',']).next() == Some("toml") {
                    fence = Some((line_of(source, range.start), String::new()));
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((line, body)) = fence.take() {
                    found.extend(fence_features(&body).into_iter().map(|name| (line, name)));
                }
            }
            Event::Text(text) if fence.is_some() => {
                if let Some((_, body)) = fence.as_mut() {
                    body.push_str(&text);
                }
            }
            Event::Code(name) => run.push((line_of(source, range.start), name.to_string())),
            Event::Text(text) => {
                let trimmed = text.trim_start();
                if !run.is_empty() && trimmed.starts_with("feature") {
                    found.append(&mut run);
                } else if !is_separator(&text) {
                    run.clear();
                }
            }
            _ => run.clear(),
        }
    }
    found
}

fn is_separator(text: &str) -> bool {
    let text = text.trim();
    text.is_empty() || SEPARATORS.contains(&text)
}

/// 解析不了的代码块是片段或示意，不算引用。`dep:x`、`crate/feature` 形式指向别的命名空间，跳过。
fn fence_features(body: &str) -> Vec<String> {
    let Ok(table) = body.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    collect(&toml::Value::Table(table), &mut names);
    names
}

fn collect(value: &toml::Value, names: &mut Vec<String>) {
    let Some(table) = value.as_table() else {
        return;
    };
    for (key, value) in table {
        match value {
            toml::Value::Array(items) if key == "features" => names.extend(
                items
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .filter(|name| !name.contains(['/', ':']))
                    .map(str::to_owned),
            ),
            toml::Value::Table(_) => collect(value, names),
            _ => {}
        }
    }
}
