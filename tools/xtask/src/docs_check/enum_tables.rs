//! 对照源码枚举变体核验 SPEC 错误类型表、DESIGN session 后端取值与 SDUI 表格行高档位表，防止新增变体遗漏文档同步。

use super::{Tracked, read, sources};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const SPEC: &str = "docs/reference/SPEC.md";
pub const DESIGN: &str = "docs/concepts/DESIGN.md";
const ERROR_HEADER: &str = "| 错误 | 变体 | HTTP 状态 | code |";
const SESSION_ROW: &str = "| `SessionPlugin` |";
const SESSION_VALUES: &str = "`session.backend` 的 ";
const SESSION_ENUM: &str = "SessionBackendKind";
pub const GLOSSARY: &str = "docs/reference/GLOSSARY.md";
pub const SDUI: &str = "crates/livecell/docs/SDUI-DESIGN.md";
const DENSITY_ENUM: &str = "TableDensity";
const DENSITY_VALUES: &str = "`TableDensity` 是表格行高的 ";
const DENSITY_HEADER: &str = "| `TableDensity` | `data-density` |";

type Table = BTreeMap<String, (usize, BTreeSet<String>)>;

/// 生产代码里 `pub enum` 的变体名；同名枚举可能出现在多个 crate，各自保留。
#[derive(Debug, Default)]
pub struct Enums {
    variants: BTreeMap<String, Vec<BTreeSet<String>>>,
}

impl Enums {
    pub fn scan(&mut self, source: &str) {
        for (start, _) in source.match_indices("pub enum ") {
            let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
            if !source[line_start..start].trim().is_empty() {
                continue;
            }
            let rest = &source[start + "pub enum ".len()..];
            let (Some(name), Some(open)) = (identifier(rest), rest.find('{')) else {
                continue;
            };
            let entry = self.variants.entry(name.to_owned()).or_default();
            entry.push(body_variants(&rest[open + 1..]));
        }
    }

    fn lookup(&self, name: &str) -> Result<&BTreeSet<String>, String> {
        match self.variants.get(name).map(Vec::as_slice) {
            None | Some([]) => Err(format!("no production `pub enum {name}` was found")),
            Some([first, rest @ ..]) if rest.iter().all(|other| other == first) => Ok(first),
            Some(_) => Err(format!("`pub enum {name}` differs between crates")),
        }
    }
}

fn identifier(text: &str) -> Option<&str> {
    let end = text
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(text.len());
    (end > 0).then_some(&text[..end])
}

/// 只看枚举体最外层：括号里的属性、字段与 tuple 成员跳过，字符串与 `//` 注释不计括号。
fn body_variants(body: &str) -> BTreeSet<String> {
    let mut variants = BTreeSet::new();
    let mut segment = String::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut characters = body.chars().peekable();
    while let Some(character) = characters.next() {
        if in_string {
            match character {
                '\\' => {
                    characters.next();
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '/' if characters.peek() == Some(&'/') => {
                for next in characters.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
            }
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' if depth == 0 => break,
            '}' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                insert_variant(&mut variants, &segment);
                segment.clear();
            }
            _ if depth == 0 => segment.push(character),
            _ => {}
        }
    }
    insert_variant(&mut variants, &segment);
    variants
}

fn insert_variant(variants: &mut BTreeSet<String>, segment: &str) {
    let name = segment
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .find(|word| word.starts_with(|character: char| character.is_ascii_uppercase()));
    if let Some(name) = name {
        variants.insert(name.to_owned());
    }
}

/// 表里每个错误类型的首行行号与变体集合；同一类型可以分多行列出。
pub fn error_table(spec: &str) -> Option<Table> {
    let lines: Vec<&str> = spec.lines().collect();
    let header = lines.iter().position(|line| line.trim() == ERROR_HEADER)?;
    let mut table = Table::new();
    for (index, line) in lines.iter().enumerate().skip(header + 2) {
        if !line.starts_with('|') {
            break;
        }
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let (Some(error), Some(listed)) = (cells.get(1), cells.get(2)) else {
            continue;
        };
        let error = error.trim_matches('`');
        let entry = table
            .entry(error.to_owned())
            .or_insert_with(|| (index + 1, BTreeSet::new()));
        entry.1.extend(listed_variants(listed));
    }
    Some(table)
}

/// 变体列在第一个全角冒号之后是说明，全角括号里是限定语，两处出现的类型名都不算变体。
fn listed_variants(cell: &str) -> BTreeSet<String> {
    let names = cell.split_once('：').map_or(cell, |(names, _)| names);
    let mut plain = String::new();
    let mut nested = 0usize;
    for character in names.chars() {
        match character {
            '（' => nested += 1,
            '）' => nested = nested.saturating_sub(1),
            _ if nested == 0 => plain.push(character),
            _ => {}
        }
    }
    plain
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| {
            span.starts_with(|character: char| character.is_ascii_uppercase())
                && identifier(span) == Some(*span)
        })
        .map(str::to_owned)
        .collect()
}

pub fn check_errors(spec: &str, enums: &Enums) -> Vec<String> {
    let Some(table) = error_table(spec) else {
        return vec![format!(
            "{SPEC} has no error table with the header `{ERROR_HEADER}`; update docs_check/enum_tables.rs to find it"
        )];
    };
    let mut failures = Vec::new();
    for (error, (line, listed)) in &table {
        let at = format!("{SPEC}:{line}");
        match enums.lookup(error) {
            Ok(variants) => failures.extend(compare(&at, error, listed, variants)),
            Err(problem) => failures.push(format!("{at}: {problem}")),
        }
    }
    failures
}

fn compare(
    at: &str,
    name: &str,
    listed: &BTreeSet<String>,
    actual: &BTreeSet<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for variant in actual.difference(listed) {
        failures.push(format!("{at}: `{name}::{variant}` is missing from the document; list it beside the other variants"));
    }
    for variant in listed.difference(actual) {
        failures.push(format!(
            "{at}: `{name}::{variant}` is listed but the enum has no such variant"
        ));
    }
    failures
}

/// DESIGN 插件表 `SessionPlugin` 行里「`session.backend` 的 」之后用「、」连接的取值。
pub fn session_values(design: &str) -> Option<(usize, BTreeSet<String>)> {
    let (index, line) = design
        .lines()
        .enumerate()
        .find(|(_, line)| line.starts_with(SESSION_ROW))?;
    Some((index + 1, joined_after(line, SESSION_VALUES)?))
}

/// `marker` 之后用「、」连接的反引号取值，遇到第一个不是「、」的连接处为止。
fn joined_after(line: &str, marker: &str) -> Option<BTreeSet<String>> {
    let mut rest = &line[line.find(marker)? + marker.len()..];
    let mut values = BTreeSet::new();
    while let Some(text) = rest.strip_prefix('`') {
        let Some((value, after)) = text.split_once('`') else {
            break;
        };
        values.insert(value.to_owned());
        match after.strip_prefix('、') {
            Some(next) => rest = next,
            None => break,
        }
    }
    Some(values)
}

pub fn check_session(design: &str, enums: &Enums) -> Vec<String> {
    let Some((line, listed)) = session_values(design) else {
        return vec![format!(
            "{DESIGN}: the `SessionPlugin` row lists no values after {SESSION_VALUES}; update docs_check/enum_tables.rs to find them"
        )];
    };
    let at = format!("{DESIGN}:{line}");
    match enums.lookup(SESSION_ENUM) {
        Ok(variants) => {
            let actual = variants.iter().map(|name| snake_case(name)).collect();
            compare(&at, SESSION_ENUM, &listed, &actual)
        }
        Err(problem) => vec![format!("{at}: {problem}")],
    }
}

/// GLOSSARY 尺寸行与 SDUI 密度表各列一遍 `TableDensity` 的档名，SDUI 表的第二列是 `data-density` 取值。
pub fn check_density(glossary: Option<&str>, sdui: Option<&str>, enums: &Enums) -> Vec<String> {
    let variants = match enums.lookup(DENSITY_ENUM) {
        Ok(variants) => variants,
        Err(problem) => return vec![format!("{SDUI}: {problem}")],
    };
    let mut failures = Vec::new();
    if let Some(glossary) = glossary {
        let row = glossary
            .lines()
            .enumerate()
            .find_map(|(index, line)| Some((index + 1, joined_after(line, DENSITY_VALUES)?)));
        failures.extend(match row {
            Some((line, listed)) => {
                compare(&format!("{GLOSSARY}:{line}"), DENSITY_ENUM, &listed, variants)
            }
            None => vec![format!("{GLOSSARY} lists no values after {DENSITY_VALUES}; update docs_check/enum_tables.rs to find them")],
        });
    }
    if let Some(sdui) = sdui {
        failures.extend(match density_table(sdui) {
            Some((line, listed, values)) => {
                let at = format!("{SDUI}:{line}");
                let wire: BTreeSet<String> = variants
                    .iter()
                    .map(|name| name.to_ascii_lowercase())
                    .collect();
                let mut found = compare(&at, DENSITY_ENUM, &listed, variants);
                found.extend(compare(&at, "data-density", &values, &wire));
                found
            }
            None => vec![format!("{SDUI} has no density table with the header `{DENSITY_HEADER}`; update docs_check/enum_tables.rs to find it")],
        });
    }
    failures
}

/// 表头行号，以及各行首列与第二列的第一个反引号取值。
fn density_table(sdui: &str) -> Option<(usize, BTreeSet<String>, BTreeSet<String>)> {
    let lines: Vec<&str> = sdui.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.starts_with(DENSITY_HEADER))?;
    let mut variants = BTreeSet::new();
    let mut values = BTreeSet::new();
    for line in lines
        .iter()
        .skip(header + 2)
        .take_while(|line| line.starts_with('|'))
    {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let first_span = |cell: Option<&&str>| {
            cell.and_then(|cell| cell.split('`').nth(1))
                .map(str::to_owned)
        };
        variants.extend(first_span(cells.get(1)));
        values.extend(first_span(cells.get(2)));
    }
    Some((header + 1, variants, values))
}

/// 与 serde `rename_all = "snake_case"` 相同的配置取值。
fn snake_case(variant: &str) -> String {
    let mut value = String::new();
    for (index, character) in variant.chars().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            value.push('_');
        }
        value.push(character.to_ascii_lowercase());
    }
    value
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let spec = tracked.is_file(SPEC);
    let design = tracked.is_file(DESIGN);
    let glossary = tracked
        .is_file(GLOSSARY)
        .then(|| read(root, GLOSSARY))
        .transpose()?;
    let sdui = tracked
        .is_file(SDUI)
        .then(|| read(root, SDUI))
        .transpose()?;
    if !spec && !design && glossary.is_none() && sdui.is_none() {
        return Ok(Vec::new());
    }
    let mut enums = Enums::default();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        enums.scan(&read(root, path)?);
    }
    let mut failures = Vec::new();
    if spec {
        failures.extend(check_errors(&read(root, SPEC)?, &enums));
    }
    if design {
        failures.extend(check_session(&read(root, DESIGN)?, &enums));
    }
    if glossary.is_some() || sdui.is_some() {
        failures.extend(check_density(glossary.as_deref(), sdui.as_deref(), &enums));
    }
    Ok(failures)
}
