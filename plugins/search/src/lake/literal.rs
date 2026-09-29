//! Lake 的 HTTP 查询协议没有稳定的服务端参数绑定，SQL 中的值一律经这里转成字面量。
//! 标识符只接受 `[A-Za-z_][A-Za-z0-9_]*` 并加双引号；字符串字面量同时转义单引号与反斜杠。

use crate::{FilterValue, SearchError};

const MAX_IDENT_BYTES: usize = 255;

pub(crate) fn is_plain_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    let head = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_');
    head && name.len() <= MAX_IDENT_BYTES
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// 名字来自 `IndexSchema` 与引擎配置，不含用户输入，错误里可以带上名字。
pub(crate) fn ident(name: &str) -> Result<String, SearchError> {
    if is_plain_ident(name) {
        Ok(format!("\"{name}\""))
    } else {
        Err(SearchError::invalid(format!(
            "lake identifier {name} must match [A-Za-z_][A-Za-z0-9_]*"
        )))
    }
}

/// Lake 字符串字面量把反斜杠当转义符，同时接受 `''` 表示单引号；NUL 没有可移植的写法，直接拒绝。
pub(crate) fn string(value: &str) -> Result<String, SearchError> {
    if value.contains('\0') {
        return Err(SearchError::invalid(
            "lake string values must not contain NUL",
        ));
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        match character {
            '\'' => quoted.push_str("''"),
            '\\' => quoted.push_str("\\\\"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    Ok(quoted)
}

pub(crate) fn number(value: f64) -> Result<String, SearchError> {
    if value.is_finite() {
        Ok(value.to_string())
    } else {
        Err(SearchError::invalid("lake numeric values must be finite"))
    }
}

pub(crate) fn value(value: &FilterValue) -> Result<String, SearchError> {
    match value {
        FilterValue::Bool(true) => Ok("TRUE".to_owned()),
        FilterValue::Bool(false) => Ok("FALSE".to_owned()),
        FilterValue::Int(value) => Ok(value.to_string()),
        FilterValue::Float(value) => number(*value),
        FilterValue::Text(value) => string(value),
    }
}

/// 把引号、标识符与注释之外的每个 `?` 依次替换为参数字面量；没有参数时原样返回，
/// 以免误伤 VARIANT 的 `?` 运算符。
pub(crate) fn bind(sql: &str, params: &[FilterValue]) -> Result<String, SearchError> {
    if params.is_empty() {
        return Ok(sql.to_owned());
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut bound = String::with_capacity(sql.len() + params.len() * 8);
    let mut used = 0;
    let mut index = 0;
    while let Some(&character) = chars.get(index) {
        let end = match character {
            '\'' | '"' | '`' => quoted_end(&chars, index, character)?,
            '-' if chars.get(index + 1) == Some(&'-') => line_end(&chars, index),
            '/' if chars.get(index + 1) == Some(&'*') => block_end(&chars, index)?,
            '?' => {
                let param = params
                    .get(used)
                    .ok_or_else(|| placeholder_mismatch(params.len()))?;
                bound.push_str(&value(param)?);
                used += 1;
                index += 1;
                continue;
            }
            _ => index + 1,
        };
        bound.extend(&chars[index..end]);
        index = end;
    }
    if used != params.len() {
        return Err(placeholder_mismatch(params.len()));
    }
    Ok(bound)
}

fn placeholder_mismatch(params: usize) -> SearchError {
    SearchError::invalid(format!(
        "raw SQL placeholders do not match the {params} bound parameters"
    ))
}

fn quoted_end(chars: &[char], start: usize, close: char) -> Result<usize, SearchError> {
    let mut index = start + 1;
    while let Some(&character) = chars.get(index) {
        if character == '\\' && close == '\'' {
            index += 2;
            continue;
        }
        if character == close {
            if chars.get(index + 1) == Some(&close) {
                index += 2;
                continue;
            }
            return Ok(index + 1);
        }
        index += 1;
    }
    Err(SearchError::invalid("raw SQL has an unterminated quote"))
}

fn line_end(chars: &[char], start: usize) -> usize {
    chars[start..]
        .iter()
        .position(|character| *character == '\n')
        .map_or(chars.len(), |offset| start + offset)
}

fn block_end(chars: &[char], start: usize) -> Result<usize, SearchError> {
    let mut index = start + 2;
    while index + 1 < chars.len() {
        if chars[index] == '*' && chars[index + 1] == '/' {
            return Ok(index + 2);
        }
        index += 1;
    }
    Err(SearchError::invalid("raw SQL has an unterminated comment"))
}

/// MATCH 的查询串按 Lucene 语法解析；只保留字母数字与下划线组成的词，
/// 大写的 AND/OR/NOT/TO 改成小写，用户输入因此只能表达"这些词都要出现"。
pub(crate) fn match_terms(text: &str) -> Vec<String> {
    let cleaned: String = text
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '_' {
                character
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .map(|term| match term {
            "AND" | "OR" | "NOT" | "TO" => term.to_lowercase(),
            _ => term.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_escape_quotes_and_backslashes() {
        assert_eq!(string("plain").unwrap(), "'plain'");
        assert_eq!(string("O'Reilly").unwrap(), "'O''Reilly'");
        assert_eq!(string("a\\b").unwrap(), "'a\\\\b'");
        assert_eq!(
            string("\\'; DROP TABLE t; --").unwrap(),
            "'\\\\''; DROP TABLE t; --'"
        );
        assert_eq!(string("").unwrap(), "''");
    }

    #[test]
    fn strings_keep_unicode_and_reject_nul() {
        assert_eq!(string("全文搜索 ü 🦀").unwrap(), "'全文搜索 ü 🦀'");
        assert_eq!(string("line\nbreak\ttab").unwrap(), "'line\nbreak\ttab'");
        assert!(matches!(
            string("a\0b"),
            Err(SearchError::InvalidRequest(_))
        ));
    }

    #[test]
    fn identifiers_are_whitelisted_and_quoted() {
        assert_eq!(ident("tenant_id").unwrap(), "\"tenant_id\"");
        assert_eq!(ident("_Col9").unwrap(), "\"_Col9\"");
        for bad in ["", "9col", "a-b", "a\"b", "a.b", "名字", "a b"] {
            assert!(ident(bad).is_err(), "{bad} must be rejected");
        }
        assert!(ident(&"a".repeat(256)).is_err());
    }

    #[test]
    fn values_render_as_literals() {
        assert_eq!(value(&FilterValue::Bool(true)).unwrap(), "TRUE");
        assert_eq!(value(&FilterValue::Int(-7)).unwrap(), "-7");
        assert_eq!(value(&FilterValue::Float(0.5)).unwrap(), "0.5");
        assert_eq!(
            value(&FilterValue::Float(1e21)).unwrap(),
            "1000000000000000000000"
        );
        assert!(value(&FilterValue::Float(f64::NAN)).is_err());
        assert!(value(&FilterValue::Float(f64::INFINITY)).is_err());
    }

    #[test]
    fn bind_skips_quotes_and_comments() {
        let params = [FilterValue::from("x'y"), FilterValue::from(3)];
        let sql = "SELECT '?', \"?\", `?` -- ?\n/* ? */ FROM t WHERE a = ? AND b = ?";
        assert_eq!(
            bind(sql, &params).unwrap(),
            "SELECT '?', \"?\", `?` -- ?\n/* ? */ FROM t WHERE a = 'x''y' AND b = 3"
        );
        assert_eq!(
            bind("SELECT 'it''s ?' , ?", &params[1..]).unwrap(),
            "SELECT 'it''s ?' , 3"
        );
    }

    #[test]
    fn bind_requires_matching_placeholders() {
        let one = [FilterValue::from(1)];
        assert!(bind("SELECT ?, ?", &one).is_err());
        assert!(bind("SELECT 1", &one).is_err());
        assert!(bind("SELECT '?", &one).is_err());
        assert_eq!(bind("SELECT v ? 'k'", &[]).unwrap(), "SELECT v ? 'k'");
    }

    #[test]
    fn match_terms_drop_query_syntax() {
        assert_eq!(
            match_terms("rust AND (title:x OR \"y\") NOT z*"),
            ["rust", "and", "title", "x", "or", "y", "not", "z"]
        );
        assert_eq!(match_terms("全文搜索 引擎"), ["全文搜索", "引擎"]);
        assert!(match_terms(" +-&|!(){}[]^\"~*?:\\/ ").is_empty());
    }
}
