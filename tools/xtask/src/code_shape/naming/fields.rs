//! tracing 字段名：错误原文写 `error`，操作名写 `operation`，时长写整数加 `_ms` 或 `_secs`，不用 Debug 打印。
//! `<字段> = %` 与 `<字段> = ?` 只出现在 tracing 宏里，所以按行判定，不识别宏名。理由见 `docs/NAMING.md` 第 7 节。

use super::types::production;

/// （误用的字段名, 现行字段名）。
const RENAMED: &[(&str, &str)] = &[("detail", "error"), ("err", "error"), ("op", "operation")];
/// 字段名或值里出现这些词时，`?` 打印的是时长。
const DURATION_WORDS: &[&str] = &[
    "elapsed", "timeout", "duration", "interval", "deadline", "budget", "delay",
];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        for (field, sigil, value) in fields(line) {
            let at = format!("{name}:{}", index + 1);
            if let Some((_, current)) = RENAMED.iter().find(|(old, _)| *old == field) {
                failures.push(format!(
                    "{at}: tracing field `{field}` is written `{current}`"
                ));
            }
            let lowered = value.to_ascii_lowercase();
            let duration = DURATION_WORDS
                .iter()
                .any(|word| field.contains(word) || lowered.contains(word));
            if sigil == '?' && !value.is_empty() && duration {
                failures.push(format!("{at}: tracing field `{field}` prints a duration with Debug; log whole milliseconds as `<name>_ms = <duration>.as_millis() as u64`"));
            }
        }
    }
    failures
}

/// 行里的 `<字段> = %<值>` 与 `<字段> = ?<值>`：（字段名, sigil, 值开头的路径表达式）。SQL 里的 `col = ?,` 值为空。
fn fields(line: &str) -> Vec<(&str, char, &str)> {
    let mut found = Vec::new();
    for (at, separator) in line.match_indices(" = ") {
        let rest = &line[at + separator.len()..];
        let Some(sigil) = rest
            .chars()
            .next()
            .filter(|sigil| matches!(sigil, '%' | '?'))
        else {
            continue;
        };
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
        let value = &rest[sigil.len_utf8()..];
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
