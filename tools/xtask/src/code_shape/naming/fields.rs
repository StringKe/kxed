//! tracing 字段名：错误原文写 `error`，操作名写 `operation`，时长写整数加 `_ms` 或 `_secs`，不用 Debug 打印。
//! `<字段> = %` 与 `<字段> = ?` 只出现在 tracing 宏里，所以按行判定，不识别宏名；改名字段的 `<字段> = <值>` 在 let、const、static 行以外同样只见于 tracing 宏。
//! 整串只有一个 Debug 时长的 `format!` 与 `format_args!` 是交给日志字段的值，同样要求整数毫秒；理由见 `docs/maintainers/NAMING.md` 第 7 节。

use super::types::production;

/// （误用的字段名, 现行字段名）。
const RENAMED: &[(&str, &str)] = &[("detail", "error"), ("err", "error"), ("op", "operation")];
/// 字段名或值里出现这些词时，`?` 打印的是时长。
const DURATION_WORDS: &[&str] = &[
    "elapsed", "timeout", "duration", "interval", "deadline", "budget", "delay",
];
/// 前两个词里有这些关键字的行（`let`、`if let`、`pub(crate) const`）里 `<名字> = <值>` 是绑定，不是 tracing 字段。
const BINDINGS: &[&str] = &["let", "const", "static"];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        let binding = line
            .split_whitespace()
            .take(2)
            .any(|word| BINDINGS.contains(&word));
        let at = format!("{name}:{}", index + 1);
        for field in shorthands(line) {
            if let Some((_, current)) = RENAMED.iter().find(|(old, _)| *old == field) {
                failures.push(format!(
                    "{at}: tracing field `{field}` is written `{current}`"
                ));
            }
        }
        for (field, sigil, value) in fields(line) {
            let renamed = RENAMED.iter().find(|(old, _)| *old == field);
            if let Some((_, current)) = renamed.filter(|_| sigil.is_some() || !binding) {
                failures.push(format!(
                    "{at}: tracing field `{field}` is written `{current}`"
                ));
            }
            let lowered = value.to_ascii_lowercase();
            let duration = DURATION_WORDS
                .iter()
                .any(|word| field.contains(word) || lowered.contains(word));
            if sigil == Some('?') && !value.is_empty() && duration {
                failures.push(format!("{at}: tracing field `{field}` prints a duration with Debug; log whole milliseconds as `<name>_ms = <duration>.as_millis() as u64`"));
            }
        }
        if let Some(argument) = debug_duration_text(line) {
            failures.push(format!("{at}: `{argument}` is formatted as bare Debug text, which ends up as a log field value; write whole milliseconds as `format!(\"{{}} ms\", <duration>.as_millis())`"));
        }
    }
    failures
}

/// 整个格式串只有一个 Debug 占位的 `format!` 与 `format_args!`，实参是时长时返回实参：这样的字符串只用作日志字段值，带散文的错误文案与 `write!` 不算。
fn debug_duration_text(line: &str) -> Option<&str> {
    ["format!(", "format_args!("].iter().find_map(|call| {
        let at = line.find(call)?;
        let rest = line[at + call.len()..].trim_start().strip_prefix('"')?;
        let (literal, after) = rest.split_once('"')?;
        let inline = literal
            .strip_prefix('{')?
            .strip_suffix(":?}")
            .or_else(|| literal.strip_prefix('{')?.strip_suffix(":#?}"))?;
        let argument = if inline.is_empty() {
            let after = after.trim_start().strip_prefix(',')?.trim_start();
            let end = after.find([',', ';']).unwrap_or(after.len());
            after[..end].trim_end().trim_end_matches(')')
        } else {
            inline
        };
        let lowered = argument.to_ascii_lowercase();
        DURATION_WORDS
            .iter()
            .any(|word| lowered.contains(word))
            .then_some(argument)
    })
}

/// 简写字段 `%<名字>` 与 `?<名字>`：字段名就是变量名。sigil 前面（跳过空白）是行首、`(` 或 `,`，Rust 表达式里没有这种写法。
fn shorthands(line: &str) -> Vec<&str> {
    line.match_indices(['%', '?'])
        .filter(|(at, _)| {
            line[..*at]
                .trim_end()
                .chars()
                .next_back()
                .is_none_or(|character| matches!(character, '(' | ','))
        })
        .map(|(at, _)| super::identifier(&line[at + 1..]))
        .filter(|field| {
            !field.is_empty() && !field.starts_with(|character: char| character.is_ascii_digit())
        })
        .collect()
}

/// 行里的 `<字段> = <值>`：（字段名, `%` 或 `?` sigil, 值开头的路径表达式）。SQL 里的 `col = ?,` 值为空。
fn fields(line: &str) -> Vec<(&str, Option<char>, &str)> {
    let mut found = Vec::new();
    for (at, separator) in line.match_indices(" = ") {
        let rest = &line[at + separator.len()..];
        let sigil = rest
            .chars()
            .next()
            .filter(|sigil| matches!(sigil, '%' | '?'));
        let before = &line[..at];
        let start = before
            .char_indices()
            .rev()
            .find(|(_, character)| !(character.is_ascii_alphanumeric() || *character == '_'))
            .map_or(0, |(position, character)| position + character.len_utf8());
        let field = &before[start..];
        if field.is_empty() {
            continue;
        }
        let value = &rest[sigil.map_or(0, char::len_utf8)..];
        let end = value
            .find(|character: char| {
                !(character.is_ascii_alphanumeric()
                    || matches!(character, '_' | '.' | ':' | '(' | ')'))
            })
            .unwrap_or(value.len());
        found.push((field, sigil, &value[..end]));
    }
    found
}
