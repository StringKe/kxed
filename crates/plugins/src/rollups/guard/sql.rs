//! 轻量级 SQL `UPDATE`/`DELETE` 解析与护栏规则求值。

use crate::rollups::error::UnmarkedSourceWriteError;
use crate::rollups::model::WatchedTableRule;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum MutationKind {
    Update(BTreeSet<String>),
    Delete,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ParsedMutation {
    pub(super) table: String,
    pub(super) kind: MutationKind,
}

pub(super) fn evaluate_violation(
    parsed: &ParsedMutation,
    rules: &[WatchedTableRule],
    ignored: &BTreeSet<String>,
    marked: &BTreeSet<String>,
) -> Option<UnmarkedSourceWriteError> {
    match &parsed.kind {
        MutationKind::Delete => {
            for rule in rules {
                if !marked.contains(&rule.rollup) {
                    return Some(UnmarkedSourceWriteError::MissingRollupMark {
                        table: parsed.table.clone(),
                        rollup: rule.rollup.clone(),
                        reason: "hard DELETE on source table".to_owned(),
                    });
                }
            }
            None
        }
        MutationKind::Update(columns) => {
            if !columns.is_empty() && columns.iter().all(|col| ignored.contains(col)) {
                return None;
            }
            for rule in rules {
                if !columns.contains(&rule.cursor_column) {
                    return Some(UnmarkedSourceWriteError::MissingCursorUpdate {
                        table: parsed.table.clone(),
                        cursor_column: rule.cursor_column.clone(),
                    });
                }
                let touched = rule
                    .watched_columns
                    .iter()
                    .find(|watched| columns.contains(*watched));
                if let Some(column) = touched {
                    if !marked.contains(&rule.rollup) {
                        return Some(UnmarkedSourceWriteError::MissingRollupMark {
                            table: parsed.table.clone(),
                            rollup: rule.rollup.clone(),
                            reason: format!("modified watched bucket column `{column}`"),
                        });
                    }
                }
            }
            None
        }
    }
}

pub(super) fn parse_mutation_sql(sql: &str) -> Option<ParsedMutation> {
    let mut trimmed = strip_leading_comments(sql);
    if starts_with_keyword_ci(trimmed, "with") {
        trimmed = strip_leading_comments(skip_cte_prefix(trimmed)?);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("delete") {
        let from_idx = find_keyword(&lower, "from")?;
        let rest = trimmed[from_idx + 4..].trim_start();
        let table = extract_table_name(rest)?;
        return Some(ParsedMutation {
            table,
            kind: MutationKind::Delete,
        });
    }
    if lower.starts_with("update") {
        let mut rest = trimmed[6..].trim_start();
        for modifier in ["low_priority ", "ignore ", "only "] {
            if rest.is_char_boundary(modifier.len())
                && rest[..modifier.len()].eq_ignore_ascii_case(modifier)
            {
                rest = rest[modifier.len()..].trim_start();
            }
        }
        let table = extract_table_name(rest)?;
        let lower_rest = rest.to_ascii_lowercase();
        let set_idx = find_keyword(&lower_rest, "set")?;
        let after_set = &rest[set_idx + 3..];
        let set_end = find_set_clause_end(after_set);
        let columns = parse_set_columns(&after_set[..set_end]);
        return Some(ParsedMutation {
            table,
            kind: MutationKind::Update(columns),
        });
    }
    None
}

/// 剥离前导空白、单行 `--` 注释与块注释 `/* ... */`，避免注释前缀绕过护栏。
fn strip_leading_comments(mut sql: &str) -> &str {
    loop {
        sql = sql.trim_start();
        if let Some(rest) = sql.strip_prefix("--") {
            match rest.find('\n') {
                Some(nl) => sql = &rest[nl + 1..],
                None => return "",
            }
            continue;
        }
        if let Some(rest) = sql.strip_prefix("/*") {
            match rest.find("*/") {
                Some(end) => sql = &rest[end + 2..],
                None => return "",
            }
            continue;
        }
        return sql;
    }
}

fn starts_with_keyword_ci(sql: &str, keyword: &str) -> bool {
    sql.is_char_boundary(keyword.len())
        && sql[..keyword.len()].eq_ignore_ascii_case(keyword)
        && sql[keyword.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == '(')
}

/// 跳过 `WITH [RECURSIVE] cte AS (...) [, ...]` 前缀，返回紧随其后的顶层主语句切片。
fn skip_cte_prefix(sql: &str) -> Option<&str> {
    let mut rest = strip_leading_comments(&sql[4..]);
    if starts_with_keyword_ci(rest, "recursive") {
        rest = strip_leading_comments(&rest[9..]);
    }
    loop {
        let after_as = advance_past_cte_as(rest)?;
        let after_body = skip_balanced_parens(strip_leading_comments(after_as))?;
        let next = strip_leading_comments(after_body);
        if let Some(more) = next.strip_prefix(',') {
            rest = strip_leading_comments(more);
        } else {
            return Some(next);
        }
    }
}

fn advance_past_cte_as(sql: &str) -> Option<&str> {
    let lower = sql.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'a' if depth == 0
                && i + 2 <= bytes.len()
                && &bytes[i..i + 2] == b"as"
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
                && (i + 2 == bytes.len()
                    || !bytes[i + 2].is_ascii_alphanumeric() && bytes[i + 2] != b'_') =>
            {
                let after = strip_leading_comments(&sql[i + 2..]);
                let after = if starts_with_keyword_ci(after, "not") {
                    let after_not = strip_leading_comments(&after[3..]);
                    if starts_with_keyword_ci(after_not, "materialized") {
                        strip_leading_comments(&after_not[12..])
                    } else {
                        after
                    }
                } else if starts_with_keyword_ci(after, "materialized") {
                    strip_leading_comments(&after[12..])
                } else {
                    after
                };
                return Some(after);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_balanced_parens(sql: &str) -> Option<&str> {
    if !sql.starts_with('(') {
        return None;
    }
    let bytes = sql.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&sql[i + 1..]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(super) fn normalize_ident(raw: &str) -> String {
    raw.trim()
        .trim_matches(|ch| matches!(ch, '`' | '"' | '[' | ']'))
        .to_ascii_lowercase()
}

fn extract_table_name(rest: &str) -> Option<String> {
    let token: String = rest
        .chars()
        .take_while(|ch| !ch.is_whitespace() && *ch != '(' && *ch != ';')
        .collect();
    if token.is_empty() {
        return None;
    }
    let last = token.rsplit('.').next().unwrap_or(&token);
    let cleaned = normalize_ident(last);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn find_keyword(lower: &str, keyword: &str) -> Option<usize> {
    for (idx, _) in lower.match_indices(keyword) {
        let before_ok = idx == 0
            || !lower[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let after = idx + keyword.len();
        let after_ok = after == lower.len()
            || !lower[after..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        if before_ok && after_ok {
            return Some(idx);
        }
    }
    None
}

fn find_set_clause_end(after_set: &str) -> usize {
    let lower = after_set.to_ascii_lowercase();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let bytes = lower.as_bytes();
    for (idx, ch) in lower.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return idx,
            _ if depth == 0 => {
                for stop in ["where", "returning", "order", "limit"] {
                    if lower[idx..].starts_with(stop)
                        && (idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric())
                        && (idx + stop.len() == bytes.len()
                            || !bytes[idx + stop.len()].is_ascii_alphanumeric())
                    {
                        return idx;
                    }
                }
            }
            _ => {}
        }
    }
    after_set.len()
}

fn parse_set_columns(clause: &str) -> BTreeSet<String> {
    let mut columns = BTreeSet::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (idx, ch) in clause.char_indices().chain([(clause.len(), ',')]) {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if let Some((lhs, _)) = clause[start..idx].split_once('=') {
                    let col = lhs.trim().rsplit('.').next().unwrap_or(lhs.trim());
                    let cleaned = normalize_ident(col);
                    if !cleaned.is_empty() {
                        columns.insert(cleaned);
                    }
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    columns
}

#[cfg(test)]
mod tests {
    use super::{parse_mutation_sql, starts_with_keyword_ci, MutationKind};

    #[test]
    fn multibyte_utf8_sql_does_not_panic() {
        assert!(!starts_with_keyword_ci("中文SELECT 1", "with"));
        assert!(!starts_with_keyword_ci("红绿蓝", "with"));
        assert!(parse_mutation_sql("中文SELECT * FROM orders").is_none());
        assert!(parse_mutation_sql("UPDATE 中文表 SET 描述 = '中文' WHERE id = 1").is_some());

        let parsed = parse_mutation_sql(
            "UPDATE orders SET note = '中文备注', amount = 10 WHERE status = '中文'",
        )
        .expect("should parse update with utf8 literals");
        assert_eq!(parsed.table, "orders");
        match parsed.kind {
            MutationKind::Update(cols) => {
                assert!(cols.contains("note"));
                assert!(cols.contains("amount"));
            }
            MutationKind::Delete => panic!("expected update"),
        }
    }
}
