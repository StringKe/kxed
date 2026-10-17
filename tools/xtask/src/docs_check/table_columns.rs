//! GFM 丢掉多出表头的单元格、给不足的补空，两行粘成一行时后一行整行消失，渲染与解析结果都看不出来，
//! 所以按原始行数单元格，与表头列数比较。行内代码与 `\|` 里的竖线不算分隔。

use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

pub(super) fn check(document: &str, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut failures = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut columns: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if closes(trimmed, open) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = opens(trimmed) {
            fence = Some(open);
            columns = None;
            continue;
        }
        if !trimmed.starts_with('|') {
            columns = None;
            continue;
        }
        if let Some(expected) = columns {
            let found = cells(trimmed);
            if found != expected && !is_delimiter(trimmed) {
                failures.push(format!("{document}:{}: a table row with {found} cells under a {expected}-column header; a merged row loses its cells when rendered, split it or escape the `|`", index + 1));
            }
            continue;
        }
        let next = lines.get(index + 1).map(|next| next.trim_start());
        if let Some(delimiter) = next.filter(|next| is_delimiter(next)) {
            let head = cells(trimmed);
            if cells(delimiter) == head {
                columns = Some(head);
            }
        }
    }
    failures
}

fn opens(line: &str) -> Option<(char, usize)> {
    let marker = line.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = line.chars().take_while(|c| *c == marker).count();
    (length >= 3).then_some((marker, length))
}

fn closes(line: &str, (marker, length): (char, usize)) -> bool {
    let run = line.chars().take_while(|c| *c == marker).count();
    run >= length && line[run * marker.len_utf8()..].trim().is_empty()
}

fn is_delimiter(line: &str) -> bool {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    !inner.is_empty()
        && inner.split('|').all(|cell| {
            let cell = cell.trim().trim_start_matches(':').trim_end_matches(':');
            !cell.is_empty() && cell.chars().all(|c| c == '-')
        })
}

fn cells(line: &str) -> usize {
    let bare = without_code(line.trim());
    let pipes: Vec<usize> = bare.match_indices('|').map(|(at, _)| at).collect();
    let mut count = pipes.len() + 1;
    if bare.starts_with('|') {
        count -= 1;
    }
    if bare.len() > 1 && bare.ends_with('|') {
        count -= 1;
    }
    count
}

fn without_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut kept = String::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if bytes.get(index + 1) == Some(&b'|') => index += 2,
            b'`' => {
                let run = bytes[index..].iter().take_while(|b| **b == b'`').count();
                let ticks = &line[index..index + run];
                match line[index + run..].find(ticks) {
                    Some(end) => index += run + end + run,
                    None => {
                        kept.push_str(ticks);
                        index += run;
                    }
                }
            }
            _ => {
                let character = line[index..].chars().next().unwrap_or_default();
                kept.push(character);
                index += character.len_utf8();
            }
        }
    }
    kept
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for document in tracked.markdown() {
        failures.extend(check(document, &read(root, document)?));
    }
    Ok(failures)
}
