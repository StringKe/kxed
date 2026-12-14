//! 公开类型名的后缀只表达一种含义：错误以 `Error` 结尾，不缩写，执行上下文叫 `Ctx`，计数快照叫 `MetricsSnapshot`，
//! 配置段叫 `Config`，来历枚举叫 `Origin`。理由与正反例见 `docs/maintainers/NAMING.md` 第 2 节。

use super::exceptions::TYPE_NAMES;
use super::{identifier, is_comment};

const ITEMS: &[&str] = &["pub struct ", "pub enum ", "pub trait ", "pub type "];
/// （缩写或误用的后缀, 现行后缀）。
const SUFFIXES: &[(&str, &str)] = &[
    ("Err", "Error"),
    ("Fut", "Future"),
    ("Reg", "Registration"),
    ("Decl", "Registration"),
    ("Opts", "Options"),
    ("Params", "Options"),
    ("Stats", "MetricsSnapshot"),
    ("Context", "Ctx"),
];
const BARE_KINDS: &[&str] = &["Kind", "EngineKind", "BackendKind"];
/// 取值类型的裸 `Mode` 与 `Policy`；授权的 `Policy<R>` 是 trait，不在此列。
const BARE_CHOICES: &[&str] = &["Mode", "Policy"];
const CONFIG_SECTION: &str = "ConfigSection";
const IMPLEMENTS: &str = "ConfigSection for ";
/// 属性与文档注释最多回看这么多行。
const LOOKAROUND: usize = 16;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = config_failures(name, lines);
    let errors = error_impls(lines);
    for (index, line) in production(lines) {
        let trimmed = line.trim_start();
        let found = ITEMS
            .iter()
            .find_map(|item| Some((*item, trimmed.strip_prefix(item)?)));
        let Some((item, rest)) = found else {
            continue;
        };
        let type_name = identifier(rest);
        if type_name.is_empty() || TYPE_NAMES.contains(&type_name) {
            continue;
        }
        let at = format!("{name}:{}", index + 1);
        let suffix = SUFFIXES
            .iter()
            .find(|(suffix, _)| type_name.len() > suffix.len() && type_name.ends_with(suffix));
        if let Some((suffix, current)) = suffix {
            failures.push(format!("{at}: `{type_name}` ends with `{suffix}`; this kind of public type ends with `{current}`"));
        }
        let data = item.trim().trim_start_matches("pub ");
        let choice = matches!(data, "enum" | "struct") && BARE_CHOICES.contains(&type_name);
        if BARE_KINDS.contains(&type_name) || choice {
            failures.push(format!("{at}: `{type_name}` has no domain prefix; facade re-exports are flat, write `<Domain>{type_name}`"));
        }
        let shared_wrapper = data == "struct" && type_name.starts_with("Shared");
        if matches!(data, "enum" | "struct") && type_name.ends_with("Source") && !shared_wrapper {
            failures.push(format!("{at}: {data} `{type_name}` ends with `Source`, which names a trait that provides a value; an enum telling where a value came from ends with `Origin`"));
        }
        let error = errors.contains(&type_name) || derives(lines, index, is_error_derive);
        if matches!(data, "enum" | "struct") && error && !type_name.ends_with("Error") {
            failures.push(format!("{at}: {data} `{type_name}` implements std::error::Error; name public error types `<Domain>Error`"));
        }
        if item == "pub struct "
            && type_name.ends_with("Settings")
            && derives(lines, index, |text| text.contains("Deserialize"))
        {
            failures.push(format!("{at}: `{type_name}` derives Deserialize; a deserialized config section ends with `Config`, `Settings` is the validated runtime form"));
        }
    }
    failures
}

/// 实现或 derive `ConfigSection` 的类型以 `Config` 结尾：derive 推导 namespace 时只去掉这个后缀。
pub(super) fn config_failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    let code: Vec<(usize, &str)> = production(lines).collect();
    for (position, &(index, line)) in code.iter().enumerate() {
        let trimmed = line.trim_start();
        let mut found = Vec::new();
        if trimmed.starts_with("impl") {
            if let Some((_, rest)) = trimmed.split_once(IMPLEMENTS) {
                found.push((index, identifier(rest)));
            }
        }
        let derive = trimmed.starts_with("#[derive(");
        if derive && attribute(&code[position..]).contains(CONFIG_SECTION) {
            found.extend(next_struct(&code[position..]));
        }
        for (at, type_name) in found {
            if !type_name.is_empty() && !type_name.ends_with("Config") {
                failures.push(format!("{name}:{}: `{type_name}` is a ConfigSection; name config sections `<Domain>Config`", at + 1));
            }
        }
    }
    failures
}

/// 非注释行，到内联的 `#[cfg(test)] mod .. {` 为止；返回（0 起行号, 行）。
pub(super) fn production<'a>(lines: &'a [&'a str]) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    let end = lines
        .windows(2)
        .position(|pair| {
            pair[0].trim() == "#[cfg(test)]"
                && pair[1].trim_start().starts_with("mod ")
                && pair[1].trim_end().ends_with('{')
        })
        .unwrap_or(lines.len());
    lines[..end]
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, line)| !is_comment(line))
}

/// 从 `#[derive(` 那一行起到 `)]` 为止的属性正文。
fn attribute(code: &[(usize, &str)]) -> String {
    let mut text = String::new();
    for (_, line) in code.iter().take(LOOKAROUND) {
        text.push_str(line);
        if line.contains(")]") {
            break;
        }
    }
    text
}

/// 属性之后的第一个 `struct`：（0 起行号, 类型名）。
fn next_struct<'a>(code: &[(usize, &'a str)]) -> Option<(usize, &'a str)> {
    code.iter().take(LOOKAROUND).find_map(|&(index, line)| {
        let rest = line.trim_start();
        let rest = match rest.strip_prefix("pub(") {
            Some(scoped) => scoped.split_once(')')?.1.trim_start(),
            None => rest.strip_prefix("pub ").unwrap_or(rest),
        };
        Some((index, identifier(rest.strip_prefix("struct ")?)))
    })
}

/// `index` 行之前紧挨着的属性行里有没有一行满足 `matches`；遇到空行或上一项的结尾就停。
fn derives(lines: &[&str], index: usize, matches: impl Fn(&str) -> bool) -> bool {
    let start = index.saturating_sub(LOOKAROUND);
    for line in lines[start..index].iter().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.ends_with('}') || trimmed.ends_with(';') {
            return false;
        }
        if !is_comment(line) && matches(trimmed) {
            return true;
        }
    }
    false
}

/// derive 列表里的 `Error` 或 `thiserror::Error` 记号；`#[error("..")]` 是小写，不算。
fn is_error_derive(text: &str) -> bool {
    text.split(|character: char| {
        !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
    })
    .any(|token| token == "Error" || token.ends_with("::Error"))
}

/// 本文件生产代码里 `impl .. Error for X` 的 X：`std::error::Error`、`core::error::Error` 或导入后的 `Error`。
fn error_impls<'a>(lines: &'a [&'a str]) -> Vec<&'a str> {
    production(lines)
        .filter_map(|(_, line)| {
            let trimmed = line.trim_start();
            if !trimmed.starts_with("impl") {
                return None;
            }
            let (before, after) = trimmed.split_once("Error for ")?;
            let bounded = before.ends_with(' ') || before.ends_with("::");
            bounded.then(|| identifier(after))
        })
        .collect()
}
