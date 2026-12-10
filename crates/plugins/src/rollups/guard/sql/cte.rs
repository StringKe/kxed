/// 剥离前导空白、单行 `--` 注释与块注释 `/* ... */`，避免注释前缀绕过护栏。
pub(super) fn strip_leading_comments(mut sql: &str) -> &str {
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

pub(super) fn starts_with_keyword_ci(sql: &str, keyword: &str) -> bool {
    sql.is_char_boundary(keyword.len())
        && sql[..keyword.len()].eq_ignore_ascii_case(keyword)
        && sql[keyword.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == '(')
}

/// 跳过 `WITH [RECURSIVE] cte AS (...) [, ...]` 前缀，返回紧随其后的顶层主语句切片。
pub(super) fn skip_cte_prefix(sql: &str) -> Option<&str> {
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
