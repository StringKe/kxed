//! crate 根导出的类型与 trait 是读者在代码里第一次见到的名字，要能在术语表里查到；按 `kxed::prelude`、`kxed::plugins`、facade 与 kxed-core 的根、
//! `crates/` 各 crate 根 `lib.rs` 的 `pub use` 逐名核对，facade 主题模块这类内联 `pub mod` 也算；前四个根文件里以文件声明的 `pub mod`（`kxed::plugin`、`kxed::logging` 等）同样核对，
//! 所以 `pub use kxed_core::plugin::*` 这类 glob 指向的名字由被指向的模块文件覆盖。`#[doc(hidden)]`、glob、外部 crate 的再导出与 `__` 开头的名字不是 kxed 定义的公开名字，也不查。

use super::prelude::{PRELUDE, leaves};
use super::rust_text::code_only;
use super::{Tracked, read};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const GLOSSARY: &str = "docs/reference/GLOSSARY.md";

const ROOTS: &[&str] = &["crates/"];
const CRATE_ROOTS: &[&str] = &[
    PRELUDE,
    "crates/kxed/src/lib.rs",
    "crates/kxed/src/plugins/mod.rs",
    "crates/core/src/lib.rs",
];
const LIB: &str = "/src/lib.rs";
/// 路径开头是这些时导出的是本 crate 或 workspace 里的名字。
const LOCAL: &[&str] = &["crate", "self", "super"];
const WORKSPACE: &str = "kxed";
/// 文件顶层的块号；行号从 1 起，不会与它相同。
const FILE: usize = 0;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut sources = Vec::new();
    for path in tracked.files().filter(|path| is_root(path, tracked)) {
        let source = read(root, path)?;
        if CRATE_ROOTS.contains(&path) {
            for module in declared_files(path, &source, tracked) {
                sources.push((module.clone(), read(root, &module)?));
            }
        }
        sources.push((path.to_owned(), source));
    }
    Ok(check(&read(root, GLOSSARY)?, &sources))
}

/// 文件顶层以文件声明的公开模块（`pub mod x;`）对应的源文件，`#[doc(hidden)]` 与 `__` 开头的模块不算。
pub(super) fn declared_files(path: &str, source: &str, tracked: &Tracked) -> Vec<String> {
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.trim_end_matches(".rs");
    let dir = if matches!(stem, "lib" | "mod") {
        parent.to_owned()
    } else {
        format!("{parent}/{stem}")
    };
    let mut hidden = false;
    let mut files = Vec::new();
    for line in source.lines() {
        if line.starts_with("#[") {
            hidden |= line.contains("doc(hidden)");
            continue;
        }
        let name = line
            .strip_prefix("pub mod ")
            .and_then(|rest| rest.strip_suffix(';'));
        if let Some(name) = name.filter(|name| !hidden && !name.starts_with("__")) {
            let flat = format!("{dir}/{name}.rs");
            let nested = format!("{dir}/{name}/mod.rs");
            files.extend(
                [flat, nested]
                    .into_iter()
                    .find(|file| tracked.is_file(file)),
            );
        }
        if !line.trim().is_empty() && !line.trim_start().starts_with("//") {
            hidden = false;
        }
    }
    files
}

/// [`CRATE_ROOTS`]，以及 `crates/` 下带 `Cargo.toml` 的 crate 的 `src/lib.rs`。
pub(super) fn is_root(path: &str, tracked: &Tracked) -> bool {
    if CRATE_ROOTS.contains(&path) {
        return true;
    }
    let Some(crate_dir) = path.strip_suffix(LIB) else {
        return false;
    };
    ROOTS.iter().any(|root| path.starts_with(root))
        && tracked.is_file(&format!("{crate_dir}/Cargo.toml"))
}

/// 每个缺条目的名字只报一次，报在第一个导出它的文件上。
pub(super) fn check(glossary: &str, sources: &[(String, String)]) -> Vec<String> {
    let words: BTreeSet<&str> = glossary
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .collect();
    let mut reported = BTreeSet::new();
    let mut failures = Vec::new();
    for (path, source) in sources {
        for (line, name) in exported_types(source) {
            if !words.contains(name.as_str()) && reported.insert(name.clone()) {
                failures.push(format!("{path}:{line}: exports `{name}`, which {GLOSSARY} does not mention; add a glossary entry for it"));
            }
        }
    }
    failures
}

/// 顶层与内联 `pub mod x { .. }` 里 `pub use` 导出的类型与 trait 名（首字母大写且不全是大写）与语句所在行；
/// `as _` 引入的 trait 取原名，别名取别名，`#[doc(hidden)]` 或 `__` 开头的模块整块不查。
pub(super) fn exported_types(source: &str) -> Vec<(usize, String)> {
    let code = code_only(source);
    let modules = modules(&code);
    let mut found = Vec::new();
    let mut hidden = false;
    let mut depth = 0;
    let mut braces = 0;
    let mut public_modules: Vec<(usize, bool, usize)> = Vec::new();
    let mut statement: Option<(usize, String)> = None;
    for (index, (raw, code)) in source.lines().zip(code.lines()).enumerate() {
        let start = braces;
        braces = (braces + code.matches('{').count()).saturating_sub(code.matches('}').count());
        public_modules.retain(|(inside, _, _)| *inside <= braces);
        let exportable = start == public_modules.len();
        let mut rest = code.trim_start();
        if let Some((_, open)) = statement.as_mut() {
            open.push(' ');
            open.push_str(code.trim());
        } else if raw.trim_start().starts_with("//") {
            continue;
        } else {
            if depth > 0 || rest.starts_with("#[") {
                hidden |= rest.contains("doc(hidden)");
                rest = after_attributes(rest, &mut depth);
                if depth > 0 || rest.is_empty() {
                    continue;
                }
            }
            if let Some(name) = rest.strip_prefix("pub mod ") {
                let hidden = std::mem::take(&mut hidden) || name.starts_with("__");
                if exportable && braces > start {
                    public_modules.push((braces, hidden, index + 1));
                }
                continue;
            }
            let Some(head) = rest.strip_prefix("pub use ") else {
                hidden = false;
                continue;
            };
            if !exportable || public_modules.iter().any(|(_, hidden, _)| *hidden) {
                hidden = false;
                continue;
            }
            statement = Some((index + 1, head.trim_end().to_owned()));
        }
        let Some((at, complete)) = statement.take_if(|(_, text)| text.trim_end().ends_with(';'))
        else {
            continue;
        };
        let complete = complete.trim_end().to_owned();
        if !std::mem::take(&mut hidden) {
            let tree = complete.trim_end_matches(';');
            let scope = public_modules.last().map_or(FILE, |(_, _, opened)| *opened);
            found.extend(
                leaves("", tree)
                    .into_iter()
                    .filter_map(|(path, _)| exported_name(&path, scope, &modules))
                    .map(|name| (at, name)),
            );
        }
    }
    found
}

/// 跳过行首的属性（可跨行，`depth` 记未闭合的 `[`），返回同一行属性之后的部分；属性未闭合时返回空。
fn after_attributes<'a>(line: &'a str, depth: &mut usize) -> &'a str {
    let mut rest = line;
    loop {
        if *depth == 0 {
            rest = rest.trim_start();
            if !rest.starts_with("#[") {
                return rest;
            }
        }
        let mut closed = None;
        for (at, character) in rest.char_indices() {
            match character {
                '[' => *depth += 1,
                ']' => {
                    *depth = depth.saturating_sub(1);
                    if *depth == 0 {
                        closed = Some(at + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        match closed {
            Some(end) => rest = &rest[end..],
            None => return "",
        }
    }
}

/// 一个导出路径的名字；外部 crate、glob、函数、常量与 `__` 开头的名字返回 None。
fn exported_name(path: &str, scope: usize, modules: &BTreeSet<(usize, &str)>) -> Option<String> {
    let (path, alias) = match path.split_once(" as ") {
        Some((path, alias)) if alias.trim() != "_" => (path.trim(), Some(alias.trim())),
        Some((path, _)) => (path.trim(), None),
        None => (path.trim(), None),
    };
    let first = path.split("::").next().unwrap_or(path);
    let local =
        LOCAL.contains(&first) || first.starts_with(WORKSPACE) || modules.contains(&(scope, first));
    let name = alias.unwrap_or_else(|| path.rsplit("::").next().unwrap_or(path));
    let typed = name.starts_with(|first: char| first.is_ascii_uppercase())
        && name.chars().any(|character| character.is_ascii_lowercase());
    (local && typed).then(|| name.to_owned())
}

/// 文件里声明的子模块名与声明它的块（块首行号，文件顶层是 [`FILE`]）：`pub use config::X` 的 `config` 只在同一块里声明过才是本 crate 的模块，
/// `pub mod http { pub use http::X; }` 里的 `http` 是外部 crate。
fn modules(code: &str) -> BTreeSet<(usize, &str)> {
    let mut found = BTreeSet::new();
    let mut blocks = Vec::new();
    for (index, line) in code.lines().enumerate() {
        if let Some(name) = declared_module(line) {
            found.insert((blocks.last().copied().unwrap_or(FILE), name));
        }
        for character in line.chars() {
            match character {
                '{' => blocks.push(index + 1),
                '}' => {
                    blocks.pop();
                }
                _ => {}
            }
        }
    }
    found
}

fn declared_module(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = line
        .strip_prefix("pub(crate) ")
        .or_else(|| line.strip_prefix("pub(super) "))
        .or_else(|| line.strip_prefix("pub "))
        .unwrap_or(line);
    let rest = line.strip_prefix("mod ")?;
    let end = rest
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(rest.len());
    Some(&rest[..end]).filter(|name| !name.is_empty())
}
