//! 文档里写出的运维命令必须是 binary 里存在的命令。xtask 不运行应用 binary，清单从声明静态提取：
//! `#[command(name = "..")]`、内建命令的 `path: &[..]` 与两个路径常量。教程的命令表与清单逐条相同，
//! SPEC 的破坏性命令清单与 `destructive` 标记逐条相同，漏改任一处都失败。

use super::markdown::{line_of, outline, Outline};
use super::{command_reserved, command_verbs, patch_retirement, read, sources, Tracked};
use crate::code_shape::naming::exceptions::COMMAND_FIXTURES;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const DECLARATIONS: &str = "crates/core/src/command/registration.rs";
const BUILTIN_MODULE: &str = "crates/kxed/src/app/cli/builtin/mod.rs";
const BUILTINS: &str = "crates/kxed/src/app/cli/";
const EXAMPLES: &str = "examples/";
pub const GUIDES: &[&str] = &["docs/guide/09-commands.md", "docs/en/guide/09-commands.md"];
pub const SPEC: &str = "docs/SPEC.md";
const TABLE_HEADS: &[&str] = &["命令", "Command"];
const DESTRUCTIVE_LIST: &str = "破坏性命令（";
const INVOCATIONS: &[&str] = &["./app ", "cargo run -- "];
const SHELLS: &[&str] = &["bash", "sh", "console"];
const ATTRIBUTE: &str = "#[command(";
const BUILTIN_PATH: &str = "path: &[";
const RESERVED_ROOTS: &str = "RESERVED_ROOTS";
const CONFIG_CHECK: &str = "CONFIG_CHECK";

/// 编进 binary 的命令（值为是否 destructive）与示例应用自己声明的命令。
#[derive(Default)]
pub struct Catalog {
    pub shipped: BTreeMap<String, bool>,
    pub samples: BTreeSet<String>,
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(DECLARATIONS) || !tracked.is_file(BUILTIN_MODULE) {
        return Ok(Vec::new());
    }
    let mut failures = Vec::new();
    let mut catalog = Catalog::default();
    for path in tracked.files().filter(|path| path.ends_with(".rs")) {
        let fixture = COMMAND_FIXTURES
            .iter()
            .any(|crate_dir| path.starts_with(crate_dir));
        let shipped = sources::is_production(path) && !fixture;
        if !shipped && !path.starts_with(EXAMPLES) {
            continue;
        }
        let source = read(root, path)?;
        for (name, destructive) in declared(&source) {
            if shipped {
                catalog.shipped.insert(name, destructive);
            } else {
                catalog.samples.insert(name);
            }
        }
        if shipped && path.starts_with(BUILTINS) {
            let paths = builtin_paths(&source).into_iter();
            catalog.shipped.extend(paths.map(|name| (name, false)));
        }
    }
    match constant(&read(root, DECLARATIONS)?, RESERVED_ROOTS) {
        Some(roots) => catalog
            .shipped
            .extend(roots.into_iter().map(|segment| (segment, false))),
        None => failures.push(missing_constant(DECLARATIONS, RESERVED_ROOTS)),
    }
    match constant(&read(root, BUILTIN_MODULE)?, CONFIG_CHECK) {
        Some(path) => catalog.shipped.extend([(path.join(" "), false)]),
        None => failures.push(missing_constant(BUILTIN_MODULE, CONFIG_CHECK)),
    }
    failures.extend(command_verbs::check(&catalog.shipped, &catalog.samples));
    for guide in GUIDES.iter().filter(|guide| !tracked.is_file(guide)) {
        failures.push(format!("{guide}: is missing; the command table that lists every command the binary has lives in this page"));
    }
    for document in tracked.markdown() {
        if patch_retirement::HISTORY
            .iter()
            .any(|history| document.starts_with(history))
        {
            continue;
        }
        let source = read(root, document)?;
        let outline = outline(&source);
        failures.extend(invocations(document, &outline, &catalog));
        if GUIDES.contains(&document) {
            failures.extend(table(document, &outline, &catalog.shipped));
        }
        if document == SPEC {
            failures.extend(destructive(&source, &catalog.shipped));
        }
    }
    failures.extend(command_reserved::run(root, tracked)?);
    Ok(failures)
}

fn missing_constant(path: &str, name: &str) -> String {
    format!("{path}: has no `const {name}` with a string list; the command names rule reads built-in command paths from it")
}

/// 非注释行；字符串里转义的引号换成空格，后面按 `"` 切分时字符串内外才不会错位。
pub(super) fn code_of(source: &str) -> String {
    let lines = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"));
    lines
        .map(|line| format!("{}\n", line.replace("\\\"", " ")))
        .collect()
}

fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// 一个源文件里 `#[command(..)]` 声明的命令路径与 `destructive` 标记。属性跨多行，字符串里的 `)]` 不算结尾。
pub fn declared(source: &str) -> Vec<(String, bool)> {
    let code = code_of(source);
    let mut found = Vec::new();
    for (at, _) in code.match_indices(ATTRIBUTE) {
        let mut name: Option<String> = None;
        let mut destructive = false;
        let mut pieces = code[at + ATTRIBUTE.len()..].split('"');
        while let Some(outside) = pieces.next() {
            let (outside, closed) = match outside.split_once(")]") {
                Some((before, _)) => (before, true),
                None => (outside, false),
            };
            destructive |= outside
                .split(|character: char| !is_word(character))
                .any(|word| word == "destructive");
            if closed {
                break;
            }
            let key = outside.trim_end().strip_suffix('=').and_then(|before| {
                before
                    .trim_end()
                    .rsplit(|character: char| !is_word(character))
                    .next()
            });
            let named = key == Some("name") && name.is_none();
            if let (true, Some(text)) = (named, pieces.next()) {
                name = Some(text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
        found.extend(
            name.filter(|name| !name.is_empty())
                .map(|name| (name, destructive)),
        );
    }
    found
}

/// 内建命令不经 derive，路径写在 `Builtin` 的 `path: &[..]` 里；同形的函数参数没有字符串字面量，不算路径。
pub fn builtin_paths(source: &str) -> Vec<String> {
    let code = code_of(source);
    let lists = code.match_indices(BUILTIN_PATH);
    lists
        .map(|(at, _)| strings(&code[at + BUILTIN_PATH.len()..]).join(" "))
        .filter(|path| !path.is_empty())
        .collect()
}

/// `const NAME: [&str; N] = [..]` 的元素。找不到时返回 None，调用方报错，不当作空清单放行。
pub fn constant(source: &str, name: &str) -> Option<Vec<String>> {
    let code = code_of(source);
    let rest = &code[code.find(&format!("const {name}:"))?..];
    let list = &rest[rest.find("= [")? + 3..];
    Some(strings(list)).filter(|items| !items.is_empty())
}

fn strings(list: &str) -> Vec<String> {
    let list = &list[..list.find(']').unwrap_or(list.len())];
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// 调用之后连续的小写 kebab-case 词；遇到选项、占位符、数字或 shell 符号即止。
fn path_words(text: &str) -> Vec<&str> {
    let segment = |word: &&str| {
        word.starts_with(|first: char| first.is_ascii_lowercase())
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    text.split_whitespace().take_while(segment).collect()
}

/// 词序列以一条命令开头（其后是位置参数），或整体是某条命令的前缀（命令组）。
fn resolves(words: &[&str], known: &BTreeSet<&str>) -> bool {
    let command = (1..=words.len()).any(|count| known.contains(words[..count].join(" ").as_str()));
    let group = format!("{} ", words.join(" "));
    command || known.iter().any(|name| name.starts_with(&group))
}

/// 行内代码与 shell 代码块里 `./app <path>`、`cargo run -- <path>` 的路径必须是一条命令或一个命令组。
/// 文档自己的 Rust 代码块声明的命令与 `examples/` 的命令是读者工程的命令，同样算存在。
pub fn invocations(document: &str, outline: &Outline, catalog: &Catalog) -> Vec<String> {
    let local: Vec<String> = outline
        .fences
        .iter()
        .filter(|fence| fence.info.starts_with("rust"))
        .flat_map(|fence| declared(&fence.body))
        .map(|(name, _)| name)
        .collect();
    let shipped = catalog.shipped.keys();
    let known: BTreeSet<&str> = shipped
        .chain(&catalog.samples)
        .chain(&local)
        .map(String::as_str)
        .collect();
    let shell = |info: &str| SHELLS.contains(&info.split_whitespace().next().unwrap_or_default());
    let fenced = outline
        .fences
        .iter()
        .filter(|fence| shell(&fence.info))
        .flat_map(|fence| {
            let lines = fence.body.lines().enumerate();
            lines.map(move |(index, line)| (fence.line + 1 + index, line.to_owned()))
        });
    let mut failures = Vec::new();
    for (line, code) in outline.inline_code.iter().cloned().chain(fenced) {
        for marker in INVOCATIONS {
            for (at, _) in code.match_indices(marker) {
                let attached = |last: char| last == '.' || last == '/' || is_word(last);
                if code[..at].ends_with(attached) {
                    continue;
                }
                let words = path_words(&code[at + marker.len()..]);
                if !words.is_empty() && !resolves(&words, &known) {
                    failures.push(format!("{document}:{line}: `{marker}{}` names no command or command group; the binary has only the commands declared with #[command(name = \"..\")] and the built-in ones listed in {}", words.join(" "), GUIDES[0]));
                }
            }
        }
    }
    failures
}

/// 教程命令表的第一列与编进 binary 的命令逐条相同：多写、漏写或写错一条都失败。
pub fn table(document: &str, outline: &Outline, shipped: &BTreeMap<String, bool>) -> Vec<String> {
    let tables = outline.tables.iter().filter(|table| {
        let head = table.head.first().map(|cell| cell.text.trim());
        head.is_some_and(|head| TABLE_HEADS.contains(&head))
    });
    let rows: Vec<_> = tables.flat_map(|table| &table.rows).collect();
    let anchor = rows.first().map_or(1, |row| row.line);
    let mut failures = Vec::new();
    let mut listed = BTreeSet::new();
    for row in rows {
        for code in row.cells.first().into_iter().flat_map(|cell| &cell.code) {
            let words = path_words(code);
            let mut prefixes = (1..=words.len())
                .rev()
                .map(|count| words[..count].join(" "));
            match prefixes.find(|name| shipped.contains_key(name)) {
                Some(name) => listed.extend([name]),
                None => failures.push(format!(
                    "{document}:{}: `{code}` in the command table is not a command the binary has",
                    row.line
                )),
            }
        }
    }
    for name in shipped.keys().filter(|name| !listed.contains(*name)) {
        failures.push(format!("{document}:{anchor}: command `{name}` is compiled into the binary but missing from the command tables; add a row whose first cell starts with it"));
    }
    failures
}

/// SPEC「破坏性命令（..）」括号里的清单与带 `destructive` 标记的命令逐条相同。
pub fn destructive(source: &str, shipped: &BTreeMap<String, bool>) -> Vec<String> {
    let Some(at) = source.find(DESTRUCTIVE_LIST) else {
        return vec![format!("{SPEC}: has no `{DESTRUCTIVE_LIST}..）` list of the commands that ask for confirmation")];
    };
    let line = line_of(source, at);
    let list = &source[at + DESTRUCTIVE_LIST.len()..];
    let list = &list[..list.find('）').unwrap_or(list.len())];
    let listed: BTreeSet<&str> = list.split('`').skip(1).step_by(2).collect();
    let marked = shipped.iter().filter(|(_, destructive)| **destructive);
    let marked: BTreeSet<&str> = marked.map(|(name, _)| name.as_str()).collect();
    let mut failures = Vec::new();
    for name in marked.difference(&listed) {
        failures.push(format!("{SPEC}:{line}: `{name}` is declared #[command(destructive)] but missing from the destructive command list"));
    }
    for name in listed.difference(&marked) {
        failures.push(format!("{SPEC}:{line}: `{name}` is in the destructive command list but no declaration of that name is #[command(destructive)]"));
    }
    failures
}
