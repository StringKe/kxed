//! 面向外部 crates.io 用户的根 `README.md` 不得包含 `[patch.crates-io]` 或仓库 git 依赖；
//! 仓库内部 `third_party/README.md` 的「补丁表」一节必须为根 `Cargo.toml` 的每个 `[patch.crates-io]` 条目保留一行说明。

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

pub(super) const MANIFEST: &str = "Cargo.toml";
pub(super) const README: &str = "README.md";
pub(super) const NOTES: &str = "third_party/README.md";
const REPOSITORY_GIT: &str = "github.com/StringKe/kxed";
const TABLE_SECTION: &str = "补丁表";
const PATCH_TABLE: &str = "[patch.crates-io]";

pub(super) fn check(manifest: &str, readme: &str, notes: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for fence in toml_fences(readme) {
        if fence.body.contains(PATCH_TABLE) {
            failures.push(format!(
                "{README}:{}: toml code block must not carry `{PATCH_TABLE}`; crates.io consumers install without local patches",
                fence.line
            ));
        }
        if fence
            .body
            .to_ascii_lowercase()
            .contains(&REPOSITORY_GIT.to_ascii_lowercase())
        {
            failures.push(format!(
                "{README}:{}: toml code block must depend on crates.io version rather than git repository `{REPOSITORY_GIT}`",
                fence.line
            ));
        }
    }
    let expected = match root_patches(manifest) {
        Ok(Some(expected)) => expected,
        Ok(None) => return failures,
        Err(message) => {
            failures.push(format!("{MANIFEST}: {message}"));
            return failures;
        }
    };
    let listed = table_crates(notes);
    for name in expected.difference(&listed) {
        failures.push(format!(
            "{NOTES} section {TABLE_SECTION} has no row for patched crate `{name}`"
        ));
    }
    failures
}

pub(super) fn has_patch_table(manifest: &str) -> bool {
    !matches!(root_patches(manifest), Ok(None))
}

fn root_patches(manifest: &str) -> Result<Option<BTreeSet<String>>, String> {
    let table: toml::Table = manifest.parse().map_err(|error| format!("{error}"))?;
    let patches = table
        .get("patch")
        .and_then(|patch| patch.get("crates-io"))
        .and_then(toml::Value::as_table);
    Ok(patches.map(|patches| patches.keys().cloned().collect()))
}

struct Fence {
    line: usize,
    body: String,
}

fn toml_fences(readme: &str) -> Vec<Fence> {
    let mut fences = Vec::new();
    let mut open: Option<Fence> = None;
    for (event, range) in Parser::new(readme).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                if info.split([' ', ',']).next() == Some("toml") =>
            {
                open = Some(Fence {
                    line: line_of(readme, range.start),
                    body: String::new(),
                });
            }
            Event::Text(text) => {
                if let Some(fence) = open.as_mut() {
                    fence.body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => fences.extend(open.take()),
            _ => {}
        }
    }
    fences
}

fn table_crates(notes: &str) -> BTreeSet<String> {
    let mut crates = BTreeSet::new();
    let mut section: Option<HeadingLevel> = None;
    let mut heading: Option<(HeadingLevel, String)> = None;
    let mut column = 0;
    let mut in_head = false;
    for event in Parser::new_ext(notes, pulldown_cmark::Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => heading = Some((level, String::new())),
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text)) = heading.take() {
                    if text.trim() == TABLE_SECTION {
                        section = Some(level);
                    } else if section.is_some_and(|open| level <= open) {
                        section = None;
                    }
                }
            }
            Event::Text(text) | Event::Code(text) if heading.is_some() => {
                if let Some((_, title)) = heading.as_mut() {
                    title.push_str(&text);
                }
            }
            Event::Start(Tag::TableHead) => in_head = true,
            Event::End(TagEnd::TableHead) => in_head = false,
            Event::Start(Tag::TableRow) => column = 0,
            Event::End(TagEnd::TableCell) => column += 1,
            Event::Code(name) if section.is_some() && !in_head && column == 0 => {
                crates.insert(name.to_string());
            }
            _ => {}
        }
    }
    crates
}

pub(super) fn line_of(source: &str, offset: usize) -> usize {
    source[..offset].matches('\n').count() + 1
}
