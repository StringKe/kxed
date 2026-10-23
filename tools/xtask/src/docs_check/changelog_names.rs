//! CHANGELOG「新增」里出现的公开类型与 `App::` 方法是读者第一次见到的名字，要能在术语表或 SPEC 里查到出处；
//! 类型名只认 facade（`lib.rs` 与 `plugins/`）导出的名字，`Arc` 这类外部名字不算。

use super::markdown::outline;
use super::spec_modules::{exports, facade_plugins, LIB, PLUGINS, SPEC};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const CHANGELOG: &str = "CHANGELOG.md";
pub const GLOSSARY: &str = "docs/GLOSSARY.md";
const SECTION: &str = "新增";
const APP: &str = "App::";
/// SPEC 第 3 节列 `App` 方法的表，首列写 `routes`、`logging(Logging)` 这样不带 `App::` 的方法名。
const APP_TABLE_HEAD: &str = "API";
const APP_TABLE_SECTION: &str = "3. App";

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if ![CHANGELOG, GLOSSARY, SPEC, LIB, PLUGINS]
        .iter()
        .all(|file| tracked.is_file(file))
    {
        return Ok(Vec::new());
    }
    let public = public_types(&read(root, LIB)?, &facade_plugins(root, tracked)?);
    Ok(check(
        &read(root, CHANGELOG)?,
        &read(root, GLOSSARY)?,
        &read(root, SPEC)?,
        &public,
    ))
}

/// facade 导出的类型与 trait 名：首字母大写且不全是大写，常量不算。
pub fn public_types(lib: &str, plugins: &str) -> BTreeSet<String> {
    let lib = exports(lib);
    let plugins = exports(plugins);
    let modules = lib
        .modules
        .into_values()
        .chain(plugins.modules.into_values());
    lib.root
        .into_iter()
        .chain(modules.flatten())
        .filter(|name| {
            name.starts_with(|first: char| first.is_ascii_uppercase())
                && name.chars().any(|character| character.is_ascii_lowercase())
        })
        .collect()
}

fn leading_identifier(text: &str) -> &str {
    let end = text
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// 行内代码引入的名字：`App::health_check(..)` 取 `App::health_check`，`Found<E>` 与 `Found(note)` 取 `Found`。
fn introduced(code: &str, public: &BTreeSet<String>) -> Option<String> {
    let code = code.trim();
    if let Some(rest) = code.strip_prefix(APP) {
        let method = leading_identifier(rest);
        return (!method.is_empty()).then(|| format!("{APP}{method}"));
    }
    let name = leading_identifier(code);
    let rest = &code[name.len()..];
    let whole = rest.is_empty() || rest.starts_with(['<', '(']);
    (public.contains(name) && whole).then(|| name.to_owned())
}

/// 术语表首列写的术语：`OpenApiPlugin、Router::api`、`unique（唯一键）、UniquePolicy` 这样按标点拆开。
fn glossary_terms(glossary: &str) -> BTreeSet<String> {
    let separator = |character: char| {
        !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
    };
    outline(glossary)
        .tables
        .iter()
        .flat_map(|table| table.rows.iter())
        .filter_map(|row| row.cells.first())
        .flat_map(|cell| {
            cell.text
                .split(separator)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|term| !term.is_empty())
        .collect()
}

fn app_table_methods(spec: &str) -> BTreeSet<String> {
    outline(spec)
        .tables
        .iter()
        .filter(|table| {
            table.section.trim().starts_with(APP_TABLE_SECTION)
                && table
                    .head
                    .first()
                    .is_some_and(|cell| cell.text.trim() == APP_TABLE_HEAD)
        })
        .flat_map(|table| table.rows.iter())
        .filter_map(|row| row.cells.first())
        .flat_map(|cell| cell.code.iter())
        .map(|code| format!("{APP}{}", leading_identifier(code.trim())))
        .collect()
}

fn mentioned(name: &str, spans: &BTreeSet<String>) -> bool {
    spans.iter().any(|span| {
        let span = span.trim();
        span.strip_prefix(name).is_some_and(|rest| {
            !rest.starts_with(|character: char| {
                character.is_ascii_alphanumeric() || character == '_'
            })
        }) || span.ends_with(&format!("::{name}"))
    })
}

pub fn check(
    changelog: &str,
    glossary: &str,
    spec: &str,
    public: &BTreeSet<String>,
) -> Vec<String> {
    let changelog = outline(changelog);
    let sections: Vec<(usize, usize)> = changelog
        .headings
        .iter()
        .enumerate()
        .filter(|(_, heading)| heading.level == 3 && heading.text.trim() == SECTION)
        .map(|(index, heading)| {
            let end = changelog.headings[index + 1..]
                .iter()
                .find(|next| next.level <= 3)
                .map_or(usize::MAX, |next| next.line);
            (heading.line, end)
        })
        .collect();
    let mut documented: BTreeSet<String> = [glossary, spec]
        .into_iter()
        .flat_map(|source| {
            outline(source)
                .inline_code
                .into_iter()
                .map(|(_, code)| code)
        })
        .collect();
    documented.extend(glossary_terms(glossary));
    documented.extend(app_table_methods(spec));
    let mut seen = BTreeSet::new();
    let mut failures = Vec::new();
    for (line, code) in &changelog.inline_code {
        if !sections
            .iter()
            .any(|(start, end)| line > start && line < end)
        {
            continue;
        }
        let Some(name) = introduced(code, public) else {
            continue;
        };
        if seen.insert(name.clone()) && !mentioned(&name, &documented) {
            failures.push(format!("{CHANGELOG}:{line}: the {SECTION} entry introduces `{name}`, but neither {GLOSSARY} nor {SPEC} mentions it; add a glossary entry or list it in a SPEC table"));
        }
    }
    failures
}
