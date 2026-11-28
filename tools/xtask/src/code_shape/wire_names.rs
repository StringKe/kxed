//! 同一个二进制里 Task 名（含别名）或 Event 名重复时，该二进制里每次 `App::start` 都失败；
//! 这里按 `#[task]`、`#[event]` 的显式 `name`、`aliases` 与类型名静态找出重名，不必等到运行。

use super::binaries::Binary;
use std::collections::{BTreeMap, HashMap};

/// 专门断言重名被拒的用例文件：两处声明都在同一个文件里时放行。
const REJECTION_TESTS: &[&str] = &[
    "crates/runtime/tests/event/naming.rs",
    "crates/kxed/tests/ui/pass/name_collisions.rs",
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Task,
    Event,
}

struct Declaration {
    kind: Kind,
    name: String,
    line: usize,
}

pub fn failures(binaries: &[Binary], read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut parsed: HashMap<&str, Vec<Declaration>> = HashMap::new();
    let mut found = BTreeMap::new();
    for binary in binaries {
        let mut first: HashMap<(Kind, String), (&str, usize)> = HashMap::new();
        for file in &binary.files {
            let declarations = parsed.entry(file.as_str()).or_insert_with(|| {
                read(file).map_or_else(Vec::new, |source| declarations(&source))
            });
            for declaration in declarations.iter() {
                let key = (declaration.kind, declaration.name.clone());
                match first.get(&key) {
                    Some(&(earlier, _))
                        if earlier == file && REJECTION_TESTS.contains(&earlier) => {}
                    Some(&(earlier, line)) => {
                        let pair = (
                            declaration.kind,
                            declaration.name.clone(),
                            file.clone(),
                            declaration.line,
                            earlier.to_owned(),
                            line,
                        );
                        found.entry(pair).or_insert_with(|| binary.root.clone());
                    }
                    None => {
                        first.insert(key, (file.as_str(), declaration.line));
                    }
                }
            }
        }
    }
    found
        .into_iter()
        .map(|((kind, name, file, line, earlier, earlier_line), root)| {
            let (label, attribute) = match kind {
                Kind::Task => ("Task", "task"),
                Kind::Event => ("Event", "event"),
            };
            format!("{file}:{line}: {label} name `{name}` is already declared at {earlier}:{earlier_line} in the binary built from {root}, so every App::start in it fails; rename one type or give it #[{attribute}(name = \"..\")]")
        })
        .collect()
}

pub fn stale_exemptions(read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    REJECTION_TESTS
        .iter()
        .filter(|file| read(file).is_none())
        .map(|file| format!("tools/xtask/src/code_shape/wire_names.rs:1: REJECTION_TESTS lists {file}, which does not exist; remove it"))
        .collect()
}

fn declarations(source: &str) -> Vec<Declaration> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some((kind, rest)) = attribute(lines[index]) else {
            index += 1;
            continue;
        };
        let start = index;
        let mut text = rest.to_owned();
        while depth(&text) > 0 && index + 1 < lines.len() {
            index += 1;
            text.push(' ');
            text.push_str(lines[index].trim());
        }
        index += 1;
        let names = arguments(&text);
        let item = lines[index.min(lines.len())..]
            .iter()
            .map(|line| line.trim())
            .find(|line| !line.is_empty() && !line.starts_with("#[") && !line.starts_with("//"));
        let ident = item.and_then(|item| item_ident(kind, item));
        let primary = names.name.or(ident);
        for name in primary.into_iter().chain(names.aliases) {
            found.push(Declaration {
                kind,
                name,
                line: start + 1,
            });
        }
    }
    found
}

/// `#[task(..)]`、`#[kxed::event]` 这类属性行：返回种类与 `#[` 之后、路径之后的文本。
fn attribute(line: &str) -> Option<(Kind, &str)> {
    let body = line.trim().strip_prefix("#[")?;
    let end = body
        .find(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
        })
        .unwrap_or(body.len());
    let kind = match body[..end].rsplit("::").next()? {
        "task" => Kind::Task,
        "event" => Kind::Event,
        _ => return None,
    };
    let rest = &body[end..];
    rest.starts_with(['(', ']']).then_some((kind, rest))
}

/// 属性里尚未闭合的方括号层数，开头的 `#[` 已经去掉，所以从 1 起算。
fn depth(text: &str) -> i32 {
    let mut depth = 1;
    let mut quoted = false;
    for character in text.chars() {
        match character {
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => depth -= 1,
            _ => {}
        }
    }
    depth
}

#[derive(Default)]
struct Names {
    name: Option<String>,
    aliases: Vec<String>,
}

fn arguments(text: &str) -> Names {
    let mut names = Names::default();
    let mut rest = text;
    while let Some(position) =
        rest.find(|character: char| character.is_ascii_alphabetic() || character == '"')
    {
        rest = &rest[position..];
        if let Some(after) = rest.strip_prefix('"') {
            rest = after.split_once('"').map_or("", |(_, tail)| tail);
            continue;
        }
        let end = rest
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        rest = tail;
        let Some(value) = tail.trim_start().strip_prefix('=') else {
            continue;
        };
        match word {
            "name" => names.name = literals(value).into_iter().next(),
            "aliases" => {
                let list = value
                    .trim_start()
                    .strip_prefix('[')
                    .and_then(|list| list.split_once(']'))
                    .map_or("", |(list, _)| list);
                names.aliases = literals(list);
            }
            _ => {}
        }
    }
    names
}

fn literals(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// `#[task]` 标在 `impl NormalTask for X` 上，`#[event]` 标在 `struct X` 上；宏的缺省名字就是 X。
fn item_ident(kind: Kind, item: &str) -> Option<String> {
    let after = match kind {
        Kind::Task => item.split_once(" for ")?.1,
        Kind::Event => item.split_once("struct ")?.1,
    };
    let after = after.trim_start();
    let end = after
        .find(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
        })
        .unwrap_or(after.len());
    let ident = after[..end].rsplit("::").next()?;
    (!ident.is_empty()).then(|| ident.to_owned())
}
