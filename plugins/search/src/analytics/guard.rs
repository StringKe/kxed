//! 原生 SQL 的只读预检。它是词法层面的白名单加黑名单，不是 SQL 解析器：PostgreSQL 与 MySQL 另外在只读事务里执行，TiDB 与 SQLite 只有这一层，生产上应让 `analytics.url` 使用只读账户。

use crate::SearchError;
use kxed_plugin_seaorm::SqlDialect;

/// 能出现在 SELECT/WITH 内部并产生写入、锁或副作用的关键字与函数名。
const DENIED: &[&str] = &[
    "INSERT",
    "UPDATE",
    "DELETE",
    "REPLACE",
    "MERGE",
    "UPSERT",
    "INTO",
    "OUTFILE",
    "DUMPFILE",
    "LOCK",
    "SHARE",
    "NEXTVAL",
    "SETVAL",
    "SET_CONFIG",
    "GET_LOCK",
    "RELEASE_LOCK",
    "LOAD_FILE",
    "LOAD_EXTENSION",
    "SLEEP",
    "BENCHMARK",
    "PG_SLEEP",
    "PG_TERMINATE_BACKEND",
    "PG_CANCEL_BACKEND",
    "LO_IMPORT",
    "LO_EXPORT",
    "DBLINK_EXEC",
];

enum Token {
    Word(String),
    Semicolon,
    Symbol(char),
}

/// 通过时返回去掉结尾分号的语句。
pub(crate) fn read_only_statement(sql: &str, dialect: SqlDialect) -> Result<&str, SearchError> {
    let (tokens, first_semicolon) = tokenize(sql, dialect)?;
    let mut significant = tokens
        .iter()
        .skip_while(|token| matches!(token, Token::Symbol('(')));
    match significant.next() {
        Some(Token::Word(word)) if word == "SELECT" || word == "WITH" => {}
        _ => return Err(rejected("raw SQL must start with SELECT or WITH")),
    }
    let mut seen_semicolon = false;
    for token in &tokens {
        match token {
            Token::Semicolon => seen_semicolon = true,
            _ if seen_semicolon => return Err(rejected("raw SQL must be a single statement")),
            Token::Word(word) if denied(word) => {
                return Err(rejected(format!("raw SQL must not use {word}")))
            }
            _ => {}
        }
    }
    Ok(match first_semicolon {
        Some(index) => &sql[..index],
        None => sql,
    })
}

fn denied(word: &str) -> bool {
    DENIED.contains(&word) || word.starts_with("PG_ADVISORY") || word.starts_with("PG_TRY_ADVISORY")
}

fn rejected(message: impl Into<String>) -> SearchError {
    SearchError::InvalidRequest(message.into())
}

fn tokenize(sql: &str, dialect: SqlDialect) -> Result<(Vec<Token>, Option<usize>), SearchError> {
    let mysql = matches!(dialect, SqlDialect::MySql | SqlDialect::TiDb);
    let sqlite = dialect == SqlDialect::Sqlite;
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let at = |index: usize| chars.get(index).map(|(_, character)| *character);
    let mut tokens = Vec::new();
    let mut first_semicolon = None;
    let mut index = 0;
    while let Some(character) = at(index) {
        match character {
            '\'' => index = read_quoted(&chars, index, '\'', true)?.1,
            'U' | 'u' if at(index + 1) == Some('&') && at(index + 2) == Some('"') => {
                let (raw, next) = read_quoted(&chars, index + 2, '"', false)?;
                let (escape, after) = read_uescape(&chars, next)?;
                let decoded = decode_unicode_ident(&raw, escape)?;
                tokens.push(Token::Word(decoded.trim().to_uppercase()));
                index = after;
            }
            '"' => {
                let (ident, next) = read_quoted(&chars, index, '"', true)?;
                tokens.push(Token::Word(ident.trim().to_uppercase()));
                index = next;
            }
            '`' => {
                let (ident, next) = read_quoted(&chars, index, '`', false)?;
                tokens.push(Token::Word(ident.trim().to_uppercase()));
                index = next;
            }
            '[' if sqlite => {
                let (ident, next) = read_quoted(&chars, index, ']', false)?;
                tokens.push(Token::Word(ident.trim().to_uppercase()));
                index = next;
            }
            '#' if mysql => index = skip_line(&chars, index),
            '-' if at(index + 1) == Some('-')
                && (!mysql || at(index + 2).is_none_or(|next| next.is_whitespace())) =>
            {
                index = skip_line(&chars, index)
            }
            '/' if at(index + 1) == Some('*') => {
                let executable = matches!(
                    (at(index + 2), at(index + 3)),
                    (Some('!'), _) | (Some('T' | 't'), Some('!'))
                );
                if mysql && executable {
                    return Err(rejected("raw SQL must not use executable comments"));
                }
                index = skip_block(&chars, index)?;
            }
            ';' => {
                first_semicolon.get_or_insert(chars[index].0);
                tokens.push(Token::Semicolon);
                index += 1;
            }
            _ if character.is_alphabetic() || character == '_' => {
                let start = index;
                while at(index)
                    .is_some_and(|next| next.is_alphanumeric() || next == '_' || next == '$')
                {
                    index += 1;
                }
                let word: String = chars[start..index].iter().map(|(_, c)| *c).collect();
                tokens.push(Token::Word(word.to_uppercase()));
            }
            _ => {
                if !character.is_whitespace() {
                    tokens.push(Token::Symbol(character));
                }
                index += 1;
            }
        }
    }
    Ok((tokens, first_semicolon))
}

/// 读取闭合符之内的内容并还原成对转义（如 `""` -> `"`）；普通引号内拒绝反斜杠。
fn read_quoted(
    chars: &[(usize, char)],
    start: usize,
    close: char,
    reject_backslash: bool,
) -> Result<(String, usize), SearchError> {
    let mut out = String::new();
    let mut index = start + 1;
    while let Some((_, character)) = chars.get(index) {
        if reject_backslash && *character == '\\' {
            return Err(rejected(
                "raw SQL must not contain backslashes inside quotes; bind the value as a parameter",
            ));
        }
        if *character == close {
            if chars.get(index + 1).map(|(_, next)| *next) == Some(close) {
                out.push(close);
                index += 2;
                continue;
            }
            return Ok((out, index + 1));
        }
        out.push(*character);
        index += 1;
    }
    Err(rejected("raw SQL has an unterminated quote"))
}

/// 解析 `U&"..."` 后可选的 `UESCAPE 'x'` 子句，缺省转义符为 `\`。
fn read_uescape(chars: &[(usize, char)], start: usize) -> Result<(char, usize), SearchError> {
    let at = |i: usize| chars.get(i).map(|(_, c)| *c);
    let mut idx = start;
    while at(idx).is_some_and(char::is_whitespace) {
        idx += 1;
    }
    let word_start = idx;
    while at(idx).is_some_and(|c| c.is_alphabetic() || c == '_') {
        idx += 1;
    }
    let word: String = chars[word_start..idx].iter().map(|(_, c)| *c).collect();
    if !word.eq_ignore_ascii_case("UESCAPE") {
        return Ok(('\\', start));
    }
    while at(idx).is_some_and(char::is_whitespace) {
        idx += 1;
    }
    if at(idx) != Some('\'') {
        return Err(rejected("raw SQL has an invalid UESCAPE clause"));
    }
    let (esc, end) = read_quoted(chars, idx, '\'', false)?;
    let mut iter = esc.chars();
    let Some(ch) = iter.next().filter(|_| iter.next().is_none()) else {
        return Err(rejected("raw SQL has an invalid UESCAPE character"));
    };
    if ch.is_ascii_hexdigit() || ch.is_whitespace() || matches!(ch, '+' | '"' | '\'') {
        return Err(rejected("raw SQL has an invalid UESCAPE character"));
    }
    Ok((ch, end))
}

fn decode_unicode_ident(raw: &str, escape: char) -> Result<String, SearchError> {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        i += 1;
        if c != escape {
            out.push(c);
            continue;
        }
        match chars.get(i).copied() {
            Some(next) if next == escape => {
                out.push(escape);
                i += 1;
            }
            Some('+') => {
                out.push(parse_hex_char(&chars, i + 1, 6)?);
                i += 7;
            }
            _ => {
                out.push(parse_hex_char(&chars, i, 4)?);
                i += 4;
            }
        }
    }
    Ok(out)
}

fn parse_hex_char(chars: &[char], start: usize, len: usize) -> Result<char, SearchError> {
    let slice = chars
        .get(start..start + len)
        .ok_or_else(|| rejected("raw SQL has an incomplete Unicode escape"))?;
    let hex: String = slice.iter().collect();
    let code = u32::from_str_radix(&hex, 16)
        .ok()
        .and_then(char::from_u32)
        .ok_or_else(|| rejected("raw SQL has an invalid Unicode escape"))?;
    Ok(code)
}

fn skip_line(chars: &[(usize, char)], start: usize) -> usize {
    let mut index = start;
    while chars
        .get(index)
        .is_some_and(|(_, character)| *character != '\n')
    {
        index += 1;
    }
    index
}

fn skip_block(chars: &[(usize, char)], start: usize) -> Result<usize, SearchError> {
    let mut depth = 1_usize;
    let mut index = start + 2;
    while let Some((_, character)) = chars.get(index) {
        let next = chars.get(index + 1).map(|(_, c)| *c);
        if *character == '/' && next == Some('*') {
            depth += 1;
            index += 2;
            continue;
        }
        if *character == '*' && next == Some('/') {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return Ok(index);
            }
            continue;
        }
        index += 1;
    }
    Err(rejected("raw SQL has an unterminated comment"))
}

#[cfg(test)]
mod tests {
    use super::read_only_statement;
    use kxed_plugin_seaorm::SqlDialect;

    #[test]
    fn quoted_identifiers_cannot_bypass_denied_functions_or_keywords() {
        for (dialect, sql) in [
            (SqlDialect::Postgres, r#"SELECT "pg_sleep"(10)"#),
            (SqlDialect::Postgres, r#"SELECT "public"."pg_sleep"(10)"#),
            (SqlDialect::Postgres, r#"SELECT "col""name", "pg_sleep"(1)"#),
            (SqlDialect::Postgres, r#"SELECT U&"pg_\0073leep"(10)"#),
            (SqlDialect::Postgres, r#"SELECT u&"pg_\+000073leep"(10)"#),
            (
                SqlDialect::Postgres,
                r#"SELECT U&"pg_!0073leep" UESCAPE '!' (10)"#,
            ),
            (SqlDialect::MySql, "SELECT `get_lock`('a', 10)"),
            (SqlDialect::TiDb, "SELECT `sleep`(5)"),
            (SqlDialect::Sqlite, "SELECT [load_extension]('x')"),
            (SqlDialect::Postgres, "SELECT [load_extension]('x')"),
            (SqlDialect::Postgres, "SELECT a[pg_sleep(1)] FROM t"),
            (SqlDialect::Postgres, r#""DELETE" FROM items"#),
        ] {
            assert!(
                read_only_statement(sql, dialect).is_err(),
                "{dialect:?} should reject: {sql}"
            );
        }
    }

    #[test]
    fn benign_quoted_columns_and_string_literals_pass() {
        assert_eq!(
            read_only_statement(
                r#"SELECT "id", "created_at", 'pg_sleep(10)' AS note FROM "orders";"#,
                SqlDialect::Postgres
            )
            .unwrap(),
            r#"SELECT "id", "created_at", 'pg_sleep(10)' AS note FROM "orders""#
        );
        assert!(read_only_statement("SELECT `id` FROM `orders`", SqlDialect::MySql).is_ok());
        assert!(read_only_statement("SELECT [id] FROM [orders]", SqlDialect::Sqlite).is_ok());
        assert!(
            read_only_statement(r#"SELECT U&"col_\0061" FROM t"#, SqlDialect::Postgres).is_ok()
        );
    }
}
