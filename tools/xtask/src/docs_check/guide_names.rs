//! 给编码代理读的说明按名字指路，名字对应的公开定义改名或删除后代理会照着写出编译不过的代码。
//! 行内代码里的 `Type::method`、`path::Type`、首字母大写的 `Type` 与 `name!` 逐段要在 `crates/`、`clients/`
//! 的生产源码里有公开定义，docs/ 与各包 docs/ 下的手册路径要指向存在的文件。

use super::code_identifiers::is_segment;
use super::markdown::outline;
use super::rust_text::code_only;
use super::{Tracked, code_paths, read, sources};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// 仓库里有技能目录时才运行，用例里的临时仓库因此不必铺这些说明。
pub const GATE: &str = ".claude/skills";
pub const DOCUMENTS: &[&str] = &[
    "docs/reference/INTENT-INDEX.md",
    "docs/reference/CAPABILITY-MAP.md",
];
pub const SKILLS: &[&str] = &[
    ".claude/skills/kxed-fly-development",
    ".claude/skills/kxed-backend-development",
];
/// 本仓库没有定义的名字：标准库与第三方、SQL 关键字、说明里的占位符。
/// 路径以这里的名字开头时整条不查（如 `std::env::var`）。
#[rustfmt::skip]
const EXTERNAL: &[&str] = &[
    "std", "core", "alloc", "tokio", "reqwest",
    "String", "Vec", "Option", "Result", "HashMap", "HashSet", "BTreeMap", "DbErr", "ActiveModel",
    "UPDATE", "Type", "X",
];
/// 路径里指向本仓库 crate 根或当前位置的段。
const ROOTS: &[&str] = &["kxed", "crate", "self", "Self", "super"];
const ITEMS: &[&str] = &["fn", "struct", "enum", "trait", "type", "const"];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let documents = documents(tracked, &mut failures);
    let codes = tracked
        .files()
        .filter(|path| is_source(path))
        .map(|path| read(root, path).map(|source| code_only(&source)))
        .collect::<Result<Vec<String>>>()?;
    let defined = definitions(codes.iter().map(String::as_str));
    for document in documents {
        failures.extend(check(&document, &read(root, &document)?, tracked, &defined));
    }
    Ok(failures)
}

/// 要核对的说明；缺掉的文件与空的技能目录记进 `failures`。
fn documents(tracked: &Tracked, failures: &mut Vec<String>) -> Vec<String> {
    let mut documents = Vec::new();
    for document in DOCUMENTS {
        match tracked.is_file(document) {
            true => documents.push((*document).to_owned()),
            false => failures.push(format!(
                "{document} is missing; restore it, or update DOCUMENTS in docs_check/guide_names.rs"
            )),
        }
    }
    for skill in SKILLS {
        let prefix = format!("{skill}/");
        let found = documents.len();
        documents.extend(
            tracked
                .files()
                .filter(|path| path.starts_with(&prefix) && path.ends_with(".md"))
                .map(str::to_owned),
        );
        if documents.len() == found {
            failures.push(format!(
                "{skill}/ has no Markdown file; restore the skill, or update SKILLS in docs_check/guide_names.rs"
            ));
        }
    }
    documents
}

/// `clients/` 里的 Rust 宿主 crate 同样写进能力说明。
fn is_source(path: &str) -> bool {
    sources::is_production(path)
        || path.starts_with("clients/") && path.contains("/src/") && path.ends_with(".rs")
}

pub fn check(
    document: &str,
    source: &str,
    tracked: &Tracked,
    defined: &BTreeSet<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for (line, code) in outline(source).inline_code {
        if let Some(path) = code_paths::repository_path(&code)
            && is_manual(path)
            && !tracked.is_file(path)
        {
            failures.push(format!(
                "{document}:{line}: `{code}` points at a manual that does not exist; it was probably renamed or removed"
            ));
        }
        let Some(segments) = segments(&code) else {
            continue;
        };
        if EXTERNAL.contains(&segments[0]) {
            continue;
        }
        let missing = segments.iter().find(|name| {
            !defined.contains(**name)
                && !EXTERNAL.contains(name)
                && !ROOTS.contains(name)
                && !name.starts_with("kxed_")
        });
        if let Some(name) = missing {
            failures.push(format!(
                "{document}:{line}: `{code}` names `{name}`, which has no public definition in the crates/ or clients/ sources; it was probably renamed or removed (only names are matched, not which type owns a method; standard library, third-party and placeholder names go in EXTERNAL of docs_check/guide_names.rs)"
            ));
        }
    }
    failures
}

fn is_manual(path: &str) -> bool {
    path.ends_with(".md")
        && (path.starts_with("docs/") || path.starts_with("crates/") && path.contains("/docs/"))
}

/// 一段行内代码里要核对的名字段；调用实参与泛型先去掉，不是名字写法返回 None。
fn segments(code: &str) -> Option<Vec<&str>> {
    let code = code.trim();
    let code = match code.find(['(', '<']) {
        Some(open) if code.ends_with([')', '>']) => &code[..open],
        _ => code,
    };
    let (path, is_macro) = match code.strip_suffix('!') {
        Some(path) => (path, true),
        None => (code, false),
    };
    let segments: Vec<&str> = path.trim_end_matches("::").split("::").collect();
    if !segments.iter().all(|segment| is_segment(segment)) {
        return None;
    }
    let named = is_macro
        || segments.len() > 1
        || segments[0].starts_with(|first: char| first.is_ascii_uppercase());
    named.then_some(segments)
}

/// 各源文件（已去掉注释与字符串）里能从外部写到的名字。按名字汇总，不区分所属类型与模块。
/// shortcut: 带 `fn $name` 这类写法的宏，调用处括号里的标识符全部算作定义，会多认实参里的类型名；
/// 出现漏报时改成按宏的匹配模式取名字。
pub fn definitions<'a>(codes: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let files: Vec<Vec<&str>> = codes.into_iter().map(tokens).collect();
    let mut found = BTreeSet::new();
    let mut generators = BTreeSet::new();
    for tokens in &files {
        for (at, token) in tokens.iter().enumerate() {
            let rest = &tokens[at + 1..];
            match (*token, rest) {
                ("pub", _) => public_item(rest, &mut found),
                ("proc_macro_derive", ["(", name, ..]) => {
                    found.insert((*name).to_owned());
                }
                ("macro_rules", ["!", name, body @ ..]) => {
                    found.insert((*name).to_owned());
                    let generates = group(body)
                        .windows(2)
                        .any(|pair| ITEMS.contains(&pair[0]) && pair[1] == "$");
                    if generates {
                        generators.insert(*name);
                    }
                }
                _ => {}
            }
        }
    }
    for tokens in &files {
        for (at, token) in tokens.iter().enumerate() {
            if generators.contains(token) && tokens.get(at + 1) == Some(&"!") {
                let arguments = group(&tokens[at + 2..]).iter();
                found.extend(
                    arguments
                        .filter(|argument| is_segment(argument))
                        .map(|argument| (*argument).to_owned()),
                );
            }
        }
    }
    found
}

/// 标识符整段成一个记号，其余非空白字符各成一个。
fn tokens(code: &str) -> Vec<&str> {
    let word = |character: char| character.is_alphanumeric() || character == '_';
    let mut tokens = Vec::new();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let length = match word(first) {
            true => rest.find(|c: char| !word(c)).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        if !first.is_whitespace() {
            tokens.push(&rest[..length]);
        }
        rest = &rest[length..];
    }
    tokens
}

/// `pub` 之后的项；`pub(crate)` 这类受限可见性以 `(` 开头，落不进任何分支。
fn public_item(mut rest: &[&str], found: &mut BTreeSet<String>) {
    loop {
        rest = match rest {
            ["async" | "unsafe" | "extern", tail @ ..] => tail,
            ["const", tail @ ..]
                if matches!(tail.first(), Some(&("fn" | "async" | "unsafe" | "extern"))) =>
            {
                tail
            }
            _ => break,
        };
    }
    match rest {
        ["use", tree @ ..] => exported(tree, found),
        ["trait", name, body @ ..] => {
            found.insert((*name).to_owned());
            // trait 的方法与关联项不写 `pub`。
            let members = braced(body).windows(2);
            found.extend(
                members
                    .filter(|pair| matches!(pair[0], "fn" | "const" | "type"))
                    .map(|pair| pair[1].to_owned()),
            );
        }
        ["enum", name, body @ ..] => {
            found.insert((*name).to_owned());
            variants(braced(body), found);
        }
        ["static", "mut", name, ..]
        | [
            "fn" | "struct" | "type" | "mod" | "union" | "const" | "static",
            name,
            ..,
        ] => {
            found.insert((*name).to_owned());
        }
        _ => {}
    }
}

/// `pub use` 树里实际导出的叶子名（`as` 之后的别名），路径中段不算。
fn exported(tree: &[&str], found: &mut BTreeSet<String>) {
    let end = tree
        .iter()
        .position(|token| *token == ";")
        .map_or(tree.len(), |at| at + 1);
    found.extend(
        tree[..end]
            .windows(2)
            .filter(|pair| matches!(pair[1], "," | "}" | ";") && is_segment(pair[0]))
            .map(|pair| pair[0].to_owned()),
    );
}

fn variants(body: &[&str], found: &mut BTreeSet<String>) {
    let mut depth = 0usize;
    let mut expecting = true;
    for token in body {
        match *token {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => depth = depth.saturating_sub(1),
            "," if depth == 0 => expecting = true,
            "#" => {}
            name if depth == 0 && expecting => {
                found.insert(name.to_owned());
                expecting = false;
            }
            _ => {}
        }
    }
}

/// 第一个 `{` 与配对括号之间的记号。
fn braced<'t, 'a>(tokens: &'t [&'a str]) -> &'t [&'a str] {
    match tokens.iter().position(|token| *token == "{") {
        Some(open) => group(&tokens[open..]),
        None => &[],
    }
}

/// `tokens` 以开括号起头时，返回它与配对括号之间的记号，否则为空。
fn group<'t, 'a>(tokens: &'t [&'a str]) -> &'t [&'a str] {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return tokens.get(1..at).unwrap_or_default();
        }
    }
    &[]
}
