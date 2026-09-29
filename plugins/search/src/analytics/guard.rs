//! 原生 SQL 的只读预检。它是词法层面的白名单加黑名单，不是 SQL 解析器：
//! PostgreSQL 与 MySQL 另外在只读事务里执行，TiDB 与 SQLite 只有这一层，
//! 生产上应让 `analytics.url` 使用只读账户。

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
            '\'' | '"' => index = skip_quoted(&chars, index, character, true)?,
            '`' => index = skip_quoted(&chars, index, '`', false)?,
            '[' if sqlite => index = skip_quoted(&chars, index, ']', false)?,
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

/// 引号内的反斜杠在各方言含义不同（MySQL 是转义符），一律拒绝，值应作为参数绑定。
fn skip_quoted(
    chars: &[(usize, char)],
    start: usize,
    close: char,
    reject_backslash: bool,
) -> Result<usize, SearchError> {
    let mut index = start + 1;
    while let Some((_, character)) = chars.get(index) {
        if reject_backslash && *character == '\\' {
            return Err(rejected(
                "raw SQL must not contain backslashes inside quotes; bind the value as a parameter",
            ));
        }
        if *character == close {
            if chars.get(index + 1).map(|(_, next)| *next) == Some(close) {
                index += 2;
                continue;
            }
            return Ok(index + 1);
        }
        index += 1;
    }
    Err(rejected("raw SQL has an unterminated quote"))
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
    let mut index = start + 2;
    while let Some((_, character)) = chars.get(index) {
        if *character == '*' && chars.get(index + 1).map(|(_, next)| *next) == Some('/') {
            return Ok(index + 2);
        }
        index += 1;
    }
    Err(rejected("raw SQL has an unterminated comment"))
}
