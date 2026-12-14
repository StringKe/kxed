//! SPEC 第 2 节的 prelude 表是读者查「prelude 里有什么」的唯一入口，按 `crates/kxed/src/prelude.rs` 的导出逐名核对，
//! 新增导出漏登记或删掉后表里残留都会让读者按表误判可用的名字。

use std::collections::BTreeSet;

pub const SPEC: &str = "docs/reference/SPEC.md";
pub const PRELUDE: &str = "crates/kxed/src/prelude.rs";
const OPENING: &str = "prelude 只放";
const MACRO_ROW: &str = "宏";
const TRAIT_ROW: &str = "匿名引入的 trait";
const NAMED_ROWS: [&str; 2] = ["类型", "其他"];
const GATED_START: &str = "打开";
const GATED_NAMES: &str = "时另有";

/// prelude.rs 的导出按 SPEC 表的行分组：宏、匿名 trait（无条件与 feature 下）、其余具名导出。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Exports {
    pub macros: BTreeSet<String>,
    pub traits: BTreeSet<String>,
    pub gated_traits: BTreeSet<String>,
    pub named: BTreeSet<String>,
}

pub fn exports(source: &str) -> Exports {
    let mut found = Exports::default();
    let mut gated = false;
    let mut attribute = false;
    let mut statement: Option<String> = None;
    for line in source.lines() {
        let line = line.trim();
        if let Some(open) = statement.as_mut() {
            open.push(' ');
            open.push_str(line);
        } else if line.starts_with("#[cfg") {
            gated = true;
            attribute = !line.ends_with(']');
            continue;
        } else if attribute {
            attribute = !line.ends_with(']');
            continue;
        } else if let Some(rest) = line.strip_prefix("pub use ") {
            statement = Some(rest.to_owned());
        } else {
            continue;
        }
        let Some(complete) = statement.as_deref().and_then(|text| text.strip_suffix(';')) else {
            continue;
        };
        for (path, anonymous) in leaves("", complete) {
            let name = path.rsplit("::").next().unwrap_or(&path).to_owned();
            if anonymous && gated {
                found.gated_traits.insert(name);
            } else if anonymous {
                found.traits.insert(name);
            } else if path.starts_with("kxed_macros::") {
                found.macros.insert(name);
            } else {
                found.named.insert(name);
            }
        }
        statement = None;
        gated = false;
    }
    found
}

/// 展开 `a::{b, c::{d as _}}` 为完整路径与是否 `as _`。
pub(super) fn leaves(prefix: &str, tree: &str) -> Vec<(String, bool)> {
    let tree = tree.trim().trim_start_matches("::");
    if let Some(open) = tree.find('{') {
        let base = format!("{prefix}{}", &tree[..open]);
        let inner = &tree[open + 1..tree.rfind('}').unwrap_or(tree.len())];
        return split_top(inner)
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .flat_map(|item| leaves(&base, item))
            .collect();
    }
    match tree.strip_suffix(" as _") {
        Some(path) => vec![(format!("{prefix}{}", path.trim()), true)],
        None => vec![(format!("{prefix}{tree}"), false)],
    }
}

fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (index, character) in text.char_indices() {
        match character {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

pub fn check(spec: &str, prelude: &str) -> Vec<String> {
    let expected = exports(prelude);
    let Some((line, rows)) = table(spec) else {
        return vec![format!(
            "{SPEC}: missing the prelude table after `{OPENING}`"
        )];
    };
    let row = |label: &str| {
        rows.iter()
            .find(|(name, _)| name == label)
            .map(|(_, cells)| cells.as_str())
            .unwrap_or("")
    };
    let trait_row = row(TRAIT_ROW);
    let (base, gated) = match trait_row.split_once(GATED_START) {
        Some((base, rest)) => (
            base,
            rest.split_once(GATED_NAMES).map_or("", |(_, names)| names),
        ),
        None => (trait_row, ""),
    };
    let named: BTreeSet<String> = NAMED_ROWS
        .iter()
        .flat_map(|label| names(row(label)))
        .collect();
    let mut macros = names(row(MACRO_ROW));
    macros.retain(|name| !expected.named.contains(name) || expected.macros.contains(name));
    let mut failures = Vec::new();
    compare(&mut failures, line, MACRO_ROW, &expected.macros, &macros);
    compare(
        &mut failures,
        line,
        TRAIT_ROW,
        &expected.traits,
        &names(base),
    );
    compare(
        &mut failures,
        line,
        &format!("{TRAIT_ROW}（feature）"),
        &expected.gated_traits,
        &names(gated),
    );
    // serde 的 `Serialize` 等与同名 derive 一起列在宏行。
    let derived: BTreeSet<String> = expected
        .named
        .difference(&expected.macros)
        .cloned()
        .collect();
    compare(&mut failures, line, "类型/其他", &derived, &named);
    failures
}

fn compare(
    failures: &mut Vec<String>,
    line: usize,
    row: &str,
    expected: &BTreeSet<String>,
    listed: &BTreeSet<String>,
) {
    for name in expected.difference(listed) {
        failures.push(format!("{SPEC}:{line}: prelude exports `{name}` but the `{row}` row of the prelude table does not list it ({PRELUDE})"));
    }
    for name in listed.difference(expected) {
        failures.push(format!("{SPEC}:{line}: the `{row}` row of the prelude table lists `{name}`, which {PRELUDE} does not export there"));
    }
}

/// 表格起始行号与各行（首格、其余单元格）。
fn table(spec: &str) -> Option<(usize, Vec<(String, String)>)> {
    let lines: Vec<&str> = spec.lines().collect();
    let opening = lines.iter().position(|line| line.starts_with(OPENING))?;
    let start = opening
        + lines[opening + 1..]
            .iter()
            .position(|line| line.starts_with('|'))?
        + 1;
    let rows = lines[start..]
        .iter()
        .take_while(|line| line.starts_with('|'))
        .filter_map(|line| {
            let (label, rest) = line.trim_matches('|').split_once('|')?;
            Some((label.trim().to_owned(), rest.to_owned()))
        })
        .collect();
    Some((start + 1, rows))
}

/// 单元格里的行内代码标识符，全角括号内的说明不算列出的名字。
fn names(cell: &str) -> BTreeSet<String> {
    let mut depth = 0usize;
    let mut plain = String::new();
    for character in cell.chars() {
        match character {
            '（' => depth += 1,
            '）' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(character),
            _ => {}
        }
    }
    plain
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| {
            span.chars()
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        })
        .filter(|span| {
            span.chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        })
        .map(str::to_owned)
        .collect()
}
