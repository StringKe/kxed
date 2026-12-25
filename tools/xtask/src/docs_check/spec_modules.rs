//! SPEC「公开名字与 prelude」的根路径表与模块表是读者查「这个名字从哪里引入」的入口，按 `crates/kxed/src/lib.rs`
//! 与 `plugins/` 的导出逐名核对：新增导出漏登记时读者在表里查不到它的路径，删掉模块后残留的行指向不存在的路径。

use super::glossary_coverage::declared_files;
use super::markdown::{Cell, Row, outline};
use super::prelude::leaves;
use super::{Tracked, read};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const SPEC: &str = "docs/reference/SPEC.md";
pub const LIB: &str = "crates/kxed/src/lib.rs";
pub const PLUGINS: &str = "crates/kxed/src/plugins/mod.rs";
const PLUGINS_MODULE: &str = "plugins";
const SECTION: &str = "公开名字与 prelude";
const ROOT_HEAD: &str = "类别";
const MODULE_HEAD: &str = "模块";
const PATH: &str = "kxed::";
/// prelude 有自己的表，由 `prelude.rs` 核对。
const OWN_TABLE: &[&str] = &["prelude"];
/// 整体再导出外部 crate 的模块，在「其他」行写模块名即可，不逐名列出。
const WHOLE: &[&str] = &["tokio"];

/// lib.rs 的公开导出：根路径上的名字，与根路径下每个内联模块（含嵌套子模块）导出的名字。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Exports {
    pub root: BTreeSet<String>,
    pub modules: BTreeMap<String, BTreeSet<String>>,
}

/// `plugins/mod.rs` 以文件声明每个 plugin 的再导出模块；读入各文件后按内联模块交给 [`exports`]。
pub fn facade_plugins(root: &Path, tracked: &Tracked) -> Result<String> {
    let source = read(root, PLUGINS)?;
    let mut files = BTreeMap::new();
    for path in declared_files(PLUGINS, &source, tracked) {
        let name = path
            .trim_end_matches("/mod.rs")
            .trim_end_matches(".rs")
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        files.insert(name, read(root, &path)?);
    }
    Ok(inline_modules(&source, &files))
}

/// 把 `pub mod x;` 换成 `pub mod x { <files[x]> }`；`files` 里没有的声明原样保留。
pub fn inline_modules(source: &str, files: &BTreeMap<String, String>) -> String {
    let mut inlined = String::with_capacity(source.len());
    for line in source.lines() {
        let declared = line
            .strip_prefix("pub mod ")
            .and_then(|rest| rest.strip_suffix(';'))
            .and_then(|name| files.get(name).map(|body| (name, body)));
        match declared {
            Some((name, body)) => {
                inlined.push_str(&format!("pub mod {name} {{\n{body}\n}}\n"));
            }
            None => {
                inlined.push_str(line);
                inlined.push('\n');
            }
        }
    }
    inlined
}

enum Frame {
    Module(String),
    Hidden,
    Other,
}

pub fn exports(source: &str) -> Exports {
    let mut found = Exports::default();
    let mut frames: Vec<Frame> = Vec::new();
    let mut hidden = false;
    let mut attribute: Option<String> = None;
    let mut statement: Option<String> = None;
    for line in source.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        if let Some(mut open) = attribute.take() {
            open.push_str(line);
            match balanced(&open) {
                true => hidden |= open.contains("doc(hidden)"),
                false => attribute = Some(open),
            }
            continue;
        }
        if line.starts_with('#') {
            match balanced(line) {
                true => hidden |= line.contains("doc(hidden)"),
                false => attribute = Some(line.to_owned()),
            }
            continue;
        }
        let pending = match statement.take() {
            Some(open) => Some(format!("{open} {line}")),
            None => line.strip_prefix("pub use ").map(str::to_owned),
        };
        if let Some(open) = pending {
            if !open.ends_with(';') {
                statement = Some(open);
                continue;
            }
            if visible(&frames) && !hidden {
                add(&mut found, &frames, names(&open[..open.len() - 1]));
            }
            hidden = false;
            continue;
        }
        module_line(&mut found, &mut frames, line, hidden);
        hidden = false;
    }
    found
}

/// `pub mod` 登记名字并为内联模块入栈；其余行只按花括号维护栈。
fn module_line(found: &mut Exports, frames: &mut Vec<Frame>, line: &str, hidden: bool) {
    let opens = line.matches('{').count();
    let closes = line.matches('}').count();
    let module = line
        .strip_prefix("pub mod ")
        .map(|rest| rest.trim_end_matches(['{', '}', ';', ' ']).trim());
    let public = !hidden && visible(frames);
    if let Some(name) = module.filter(|_| public) {
        add(found, frames, [name.to_owned()]);
        if frames.is_empty() && opens > 0 {
            found.modules.entry(name.to_owned()).or_default();
        }
    }
    for index in 0..opens {
        frames.push(match module {
            Some(name) if index == 0 && public => Frame::Module(name.to_owned()),
            Some(_) if index == 0 => Frame::Hidden,
            _ => Frame::Other,
        });
    }
    for _ in 0..closes {
        frames.pop();
    }
}

fn balanced(text: &str) -> bool {
    text.matches('[').count() == text.matches(']').count()
}

/// 只有全部外层都是公开内联模块时，其中的导出才属于公开路径。
fn visible(frames: &[Frame]) -> bool {
    frames.iter().all(|frame| matches!(frame, Frame::Module(_)))
}

fn add(found: &mut Exports, frames: &[Frame], names: impl IntoIterator<Item = String>) {
    match frames.first() {
        Some(Frame::Module(top)) => found.modules.entry(top.clone()).or_default().extend(names),
        _ => found.root.extend(names),
    }
}

/// `a::{b, c as d}` 的导出名：有 `as` 取别名，否则取末段；`as _` 与 `*` 不产生名字。
fn names(tree: &str) -> Vec<String> {
    leaves("", tree)
        .into_iter()
        .filter(|(_, anonymous)| !anonymous)
        .map(|(path, _)| match path.split_once(" as ") {
            Some((_, alias)) => alias.trim().to_owned(),
            None => path.rsplit("::").next().unwrap_or(&path).trim().to_owned(),
        })
        .filter(|name| identifier(name))
        .collect()
}

fn identifier(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// 单元格里行内代码写出的名字：带路径的取末段，宏名后的 `!` 去掉。
fn code_names<'a>(cells: impl IntoIterator<Item = &'a Cell>) -> BTreeSet<String> {
    cells
        .into_iter()
        .flat_map(|cell| cell.code.iter())
        .filter_map(|code| {
            let code = code.trim().trim_end_matches('!');
            let name = code.rsplit("::").next().unwrap_or(code);
            identifier(name).then(|| name.to_owned())
        })
        .collect()
}

/// `plugins/` 的每个 `pub mod <name>` 对应模块表里标签为 `kxed::plugins::<name>` 的一行。
fn expected_modules(
    lib: &Exports,
    plugins: &str,
) -> BTreeMap<String, (&'static str, BTreeSet<String>)> {
    let own = |name: &String| OWN_TABLE.contains(&name.as_str()) || WHOLE.contains(&name.as_str());
    let mut modules: BTreeMap<String, (&'static str, BTreeSet<String>)> = lib
        .modules
        .iter()
        .filter(|(module, _)| !own(module))
        .map(|(module, names)| (module.clone(), (LIB, names.clone())))
        .collect();
    let facade = exports(plugins).modules.into_iter();
    modules.extend(
        facade.map(|(module, names)| (format!("{PLUGINS_MODULE}::{module}"), (PLUGINS, names))),
    );
    modules
}

pub fn check(spec: &str, lib: &str, plugins: &str) -> Vec<String> {
    let outline = outline(spec);
    let in_section = |head: &str| {
        outline.tables.iter().find(|table| {
            table.section.trim() == SECTION
                && table
                    .head
                    .first()
                    .is_some_and(|cell| cell.text.trim() == head)
        })
    };
    let (Some(root_table), Some(module_table)) = (in_section(ROOT_HEAD), in_section(MODULE_HEAD))
    else {
        return vec![format!(
            "{SPEC}: the `{SECTION}` section needs the root-path table (first column `{ROOT_HEAD}`) and the module table (first column `{MODULE_HEAD}`)"
        )];
    };
    let line = module_table.rows.first().map_or(0, |row| row.line);
    let mut rows: BTreeMap<String, (usize, BTreeSet<String>)> = BTreeMap::new();
    for row in &module_table.rows {
        let label = row.cells.first().map_or(&[][..], |cell| &cell.code[..]);
        if let Some(module) = label.iter().find_map(|code| code.strip_prefix(PATH)) {
            let written = code_names(row.cells.iter().skip(1));
            rows.insert(module.to_owned(), (row.line, written));
        }
    }
    let plugin_row = |row: &&Row| {
        let label = row.cells.first().map_or(&[][..], |cell| &cell.code[..]);
        label
            .iter()
            .any(|code| code.starts_with(&format!("{PATH}{PLUGINS_MODULE}::")))
    };
    let mut listed = code_names(root_table.rows.iter().flat_map(|row| row.cells.iter()));
    listed.extend(code_names(
        module_table
            .rows
            .iter()
            .filter(|row| !plugin_row(row))
            .flat_map(|row| row.cells.iter()),
    ));
    let expected = exports(lib);
    let modules = expected_modules(&expected, plugins);
    let mut failures = Vec::new();
    let own = |name: &String| OWN_TABLE.contains(&name.as_str());
    let has_row =
        |name: &String| expected.modules.contains_key(name) && !WHOLE.contains(&name.as_str());
    for name in expected
        .root
        .iter()
        .filter(|name| !own(name) && !has_row(name) && !listed.contains(*name))
    {
        failures.push(format!("{SPEC}:{line}: {LIB} exports `{PATH}{name}` but neither the root-path table nor the module table lists it"));
    }
    for (module, (source, names)) in &modules {
        let Some((row, written)) = rows.get(module) else {
            failures.push(format!("{SPEC}:{line}: {source} declares the public module `{PATH}{module}` but the module table has no `{PATH}{module}` row"));
            continue;
        };
        for name in names.difference(written) {
            failures.push(format!("{SPEC}:{row}: {source} exports `{PATH}{module}::{name}` but the `{PATH}{module}` row of the module table does not list it"));
        }
    }
    for (module, (row, _)) in rows
        .iter()
        .filter(|(module, _)| !modules.contains_key(*module) && !expected.root.contains(*module))
    {
        failures.push(format!("{SPEC}:{row}: the module table has a `{PATH}{module}` row, but neither {LIB} nor {PLUGINS} exports such a module"));
    }
    failures
}
