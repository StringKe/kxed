//! 语句形状：SeaORM 交来的 SQL 已是占位符形式，手写 SQL 里内联的字面量仍可能带用户数据，记录前一律换成 `?`。
//! 反斜杠与双引号的含义随方言不同，判定不了的地方宁可多删：字面量的边界读不准时，其后整段都不记。

#[cfg(test)]
mod tests;

pub(crate) const MAX_SQL_BYTES: usize = 1024;
const TRUNCATED: &str = " ...";

/// 语句的方言，取自 `kxed-plugins::seaorm` 事件的 `backend` 字段；没有或不认识时是 `Unknown`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dialect {
    Postgres,
    MySql,
    Sqlite,
    Unknown,
}

impl Dialect {
    pub(crate) fn of(backend: &str) -> Self {
        match backend {
            "postgres" => Self::Postgres,
            "mysql" => Self::MySql,
            "sqlite" => Self::Sqlite,
            _ => Self::Unknown,
        }
    }
}

/// 字面量里的反斜杠：转义下一个字符、只是普通字符，或无法判定（方言未知时，两种读法会切出不同的字面量边界）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Backslash {
    Escape,
    Plain,
    Ambiguous,
}

/// 单引号字符串（含 `E'..'`、`X'..'` 这类前缀）、`$$..$$` 与 `$tag$..$tag$`、MySQL 与未知方言的双引号内容、不属于标识符的数字换成 `?`；注释去掉；`$1`、`?` 占位符、反引号标识符与 PostgreSQL、SQLite 的双引号标识符保留；连续空白合并成一个空格。
/// 字面量边界无法判定时写 `? ...` 并丢掉其余部分；结果超过 1024 字节时截到 1024 字节再接 ` ...`。
pub(crate) fn statement_shape(sql: &str, dialect: Dialect) -> String {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len().min(MAX_SQL_BYTES + TRUNCATED.len()));
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if out.len() >= MAX_SQL_BYTES {
            truncate(&mut out);
            return out;
        }
        at += 1;
        let next = chars.get(at).copied();
        match c {
            '\'' => {
                let prefix = literal_prefix(&out).map(|(c, _)| c);
                let backslash = single_quoted(dialect, prefix);
                drop_literal_prefix(&mut out);
                if !redact_literal(&chars, &mut at, '\'', backslash, &mut out) {
                    return out;
                }
            }
            '"' if matches!(dialect, Dialect::Postgres | Dialect::Sqlite) => {
                at = copy_quoted(&chars, at, '"', &mut out);
            }
            '"' => {
                if !redact_literal(&chars, &mut at, '"', Backslash::Ambiguous, &mut out) {
                    return out;
                }
            }
            '`' => at = copy_quoted(&chars, at, '`', &mut out),
            '$' if !out.chars().next_back().is_some_and(identifier) => {
                match dollar_tag(&chars, at) {
                    Some(tag) => {
                        at = skip_dollar_quoted(&chars, at + tag.chars().count() + 1, &tag);
                        out.push('?');
                    }
                    None => {
                        out.push('$');
                        while let Some(digit) = chars.get(at).filter(|c| c.is_ascii_digit()) {
                            out.push(*digit);
                            at += 1;
                        }
                    }
                }
            }
            '#' if matches!(dialect, Dialect::MySql | Dialect::Unknown) => {
                at = skip_line_comment(&chars, at);
                space(&mut out);
            }
            '-' if next == Some('-') => {
                at = skip_line_comment(&chars, at + 1);
                space(&mut out);
            }
            '/' if next == Some('*') => {
                at = skip_block_comment(&chars, at + 1);
                space(&mut out);
            }
            c if c.is_whitespace() => space(&mut out),
            c if c.is_ascii_digit() && !out.chars().next_back().is_some_and(identifier) => {
                let number = |c: &char| c.is_ascii_alphanumeric() || *c == '.' || *c == '_';
                at += chars[at..].iter().take_while(|c| number(c)).count();
                out.push('?');
            }
            c => out.push(c),
        }
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    if out.len() > MAX_SQL_BYTES {
        truncate(&mut out);
    }
    out
}

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
}

/// PostgreSQL 只在 `E'..'` 里转义反斜杠，SQLite 从不转义；MySQL 若开 `NO_BACKSLASH_ESCAPES` 则反斜杠不转义，与未知方言同样按歧义截断。
fn single_quoted(dialect: Dialect, prefix: Option<char>) -> Backslash {
    let escaped = prefix.is_some_and(|c| c.eq_ignore_ascii_case(&'e'));
    match dialect {
        Dialect::MySql => Backslash::Ambiguous,
        _ if escaped => Backslash::Escape,
        Dialect::Postgres | Dialect::Sqlite => Backslash::Plain,
        Dialect::Unknown => Backslash::Ambiguous,
    }
}

fn skip_line_comment(chars: &[char], start: usize) -> usize {
    chars[start..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(chars.len(), |end| start + end + 1)
}

fn skip_block_comment(chars: &[char], mut at: usize) -> usize {
    let mut depth = 1_usize;
    while let Some(&c) = chars.get(at) {
        let next = chars.get(at + 1).copied();
        if c == '/' && next == Some('*') {
            depth += 1;
            at += 2;
            continue;
        }
        if c == '*' && next == Some('/') {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
            continue;
        }
        at += 1;
    }
    chars.len()
}

/// `E'..'`、`X'..'`、`N'..'`、`B'..'` 与 `U&'..'` 的前缀：首字母与前缀的字符数；前缀前面紧挨标识符字符时它是标识符的一部分。
fn literal_prefix(out: &str) -> Option<(char, usize)> {
    let tail: Vec<char> = out.chars().rev().take(3).collect();
    let free = |at: usize| !tail.get(at).is_some_and(|c| identifier(*c));
    match tail.as_slice() {
        ['&', u, ..] if u.eq_ignore_ascii_case(&'u') && free(2) => Some((*u, 2)),
        [c, ..] if "eExXnNbB".contains(*c) && free(1) => Some((*c, 1)),
        _ => None,
    }
}

/// 前缀属于字面量，一并去掉。
fn drop_literal_prefix(out: &mut String) {
    if let Some((_, len)) = literal_prefix(out) {
        for _ in 0..len {
            out.pop();
        }
    }
}

/// 跳过一个以 `quote` 开头的字面量并写一个 `?`。边界读不准时写 `? ...` 并返回 `false`，调用方丢掉其余部分。
fn redact_literal(
    chars: &[char],
    at: &mut usize,
    quote: char,
    backslash: Backslash,
    out: &mut String,
) -> bool {
    out.push('?');
    while let Some(&c) = chars.get(*at) {
        *at += 1;
        if c == '\\' {
            match backslash {
                Backslash::Escape => *at += 1,
                Backslash::Plain => {}
                Backslash::Ambiguous => {
                    out.push_str(TRUNCATED);
                    return false;
                }
            }
        } else if c == quote {
            if chars.get(*at) != Some(&quote) {
                return true;
            }
            *at += 1;
        }
    }
    true
}

fn copy_quoted(chars: &[char], mut at: usize, quote: char, out: &mut String) -> usize {
    out.push(quote);
    while let Some(&c) = chars.get(at) {
        at += 1;
        out.push(c);
        if c == quote {
            break;
        }
    }
    at
}

/// `$$` 或 `$tag$` 的 tag（可为空）；`at` 指向 `$` 之后。`$1` 这类占位符不是。
fn dollar_tag(chars: &[char], at: usize) -> Option<String> {
    let first = chars.get(at)?;
    if *first != '$' && !(first.is_alphabetic() || *first == '_') {
        return None;
    }
    let tag: String = chars[at..]
        .iter()
        .take_while(|c| c.is_alphanumeric() || **c == '_')
        .collect();
    (chars.get(at + tag.chars().count()) == Some(&'$')).then_some(tag)
}

/// 跳到与开头相同的 `$tag$` 之后，没有闭合时到语句末尾。
fn skip_dollar_quoted(chars: &[char], body: usize, tag: &str) -> usize {
    let close: Vec<char> = format!("${tag}$").chars().collect();
    let rest = chars.get(body..).unwrap_or_default();
    match rest
        .windows(close.len())
        .position(|window| window == close.as_slice())
    {
        Some(end) => body + end + close.len(),
        None => chars.len(),
    }
}

fn truncate(out: &mut String) {
    let mut end = MAX_SQL_BYTES.min(out.len());
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out.push_str(TRUNCATED);
}
