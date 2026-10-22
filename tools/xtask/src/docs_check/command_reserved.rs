//! 命令保留名在 kxed-core 定义，kxed-macros 不能依赖它而留一份副本，facade 的分发与命令树也要认 `serve` 与 `help`；
//! 三处逐项相同，facade 不再写保留词字面量（`serve` 常量除外，它的值必须在保留根里），漏改任一处都失败。

use super::command_names::code_of;
use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

const CORE: &str = "crates/core/src/command/registration.rs";
const MACROS: &str = "crates/macros/src/expand/command/rules.rs";
const TREE: &str = "crates/kxed/src/app/cli/tree.rs";
const DISPATCH: &str = "crates/kxed/src/app/cli/dispatch.rs";
const LISTS: &[&str] = &["RESERVED_ROOTS", "RESERVED_SHORTS", "GLOBAL_OPTIONS"];
const FORCE: &str = "FORCE_OPTION";
const SERVE: &str = "SERVE";
const ROOTS: &str = "RESERVED_ROOTS";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if ![CORE, MACROS, TREE, DISPATCH]
        .iter()
        .all(|path| tracked.is_file(path))
    {
        return Ok(Vec::new());
    }
    Ok(check(
        &read(root, CORE)?,
        &read(root, MACROS)?,
        &read(root, TREE)?,
        &read(root, DISPATCH)?,
    ))
}

pub fn check(core: &str, macros: &str, tree: &str, dispatch: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for name in LISTS {
        match (list(core, name), list(macros, name)) {
            (Some(core_items), Some(macro_items)) if core_items != macro_items => failures.push(format!("{MACROS}: `const {name}` is {macro_items:?} but {CORE} has {core_items:?}; keep the copy in kxed-macros identical to kxed-core")),
            (Some(_), Some(_)) => {}
            (None, _) => failures.push(unreadable(CORE, name)),
            (_, None) => failures.push(unreadable(MACROS, name)),
        }
    }
    match (scalar(core, FORCE), scalar(macros, FORCE)) {
        (Some(core_value), Some(macro_value)) if core_value != macro_value => failures.push(format!("{MACROS}: `const {FORCE}` is `{macro_value}` but {CORE} has `{core_value}`; keep the copy in kxed-macros identical to kxed-core")),
        (Some(_), Some(_)) => {}
        (None, _) => failures.push(unreadable(CORE, FORCE)),
        (_, None) => failures.push(unreadable(MACROS, FORCE)),
    }
    let Some(roots) = list(core, ROOTS) else {
        return failures;
    };
    match scalar(tree, SERVE) {
        Some(serve) if !roots.contains(&serve) => failures.push(format!(
            "{TREE}: `const {SERVE}` is `{serve}`, which is not in `{ROOTS}` of {CORE}"
        )),
        Some(_) => {}
        None => failures.push(unreadable(TREE, SERVE)),
    }
    for (path, source) in [(TREE, tree), (DISPATCH, dispatch)] {
        for word in &roots {
            let literal = format!("\"{word}\"");
            let spelled = code_of(source)
                .lines()
                .filter(|line| !line.trim_start().starts_with(&format!("const {SERVE}:")))
                .any(|line| line.contains(&literal));
            if spelled {
                failures.push(format!("{path}: spells the reserved command word {literal}; read it from `{ROOTS}` of {CORE}"));
            }
        }
    }
    failures
}

fn unreadable(path: &str, name: &str) -> String {
    format!("{path}: has no `const {name}` the reserved names rule can read; keep it a plain list or literal of strings, chars and constants declared in the same file")
}

/// `const NAME: [..; N] = [..];` 的元素，元素可以是字符串、字符或同文件里声明的常量名；读不出时返回 None。
fn list(source: &str, name: &str) -> Option<Vec<String>> {
    let code = code_of(source);
    let rest = &code[code.find(&format!("const {name}:"))?..];
    let body = &rest[rest.find("= [")? + 3..];
    let body = &body[..body.find(']')?];
    let items = body
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| value(&code, item))
        .collect::<Option<Vec<_>>>()?;
    Some(items).filter(|items| !items.is_empty())
}

/// `const NAME: &str = "..";` 或 `char` 常量的值。
fn scalar(source: &str, name: &str) -> Option<String> {
    let code = code_of(source);
    let rest = &code[code.find(&format!("const {name}:"))?..];
    let text = rest[rest.find('=')? + 1..].split(';').next()?;
    value(&code, text.trim())
}

fn value(code: &str, item: &str) -> Option<String> {
    for quote in ['"', '\''] {
        if let Some(inner) = item
            .strip_prefix(quote)
            .and_then(|inner| inner.strip_suffix(quote))
        {
            return Some(inner.to_owned());
        }
    }
    let declared = code.find(&format!("const {item}:"))?;
    let rest = &code[declared..];
    let literal = rest[rest.find('=')? + 1..].split(';').next()?.trim();
    ['"', '\''].iter().find_map(|quote| {
        literal
            .strip_prefix(*quote)
            .and_then(|inner| inner.strip_suffix(*quote))
            .map(str::to_owned)
    })
}
