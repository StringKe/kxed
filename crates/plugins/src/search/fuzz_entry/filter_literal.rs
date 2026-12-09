//! fuzz target `search_filter_literal` 的入口：输入按第一个 `0` 字节分成过滤值与一段原始 SQL。
//! 过滤值经 Meilisearch、Typesense 与 Lake 的转义后必须原样还原，不能逃出引号；原始 SQL 能否绑定只取决于占位符，不取决于参数值。

use crate::analytics::lake::literal;
use crate::search::meilisearch::filter as meilisearch;
use crate::search::typesense::filter as typesense;
use crate::search::FilterValue;

/// 三种后端都接受这个值时返回 true；含反引号的值只验 Typesense 拒绝它。
pub fn filter_literal(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let (value, sql) = text.split_once('\0').unwrap_or((text, ""));
    assert_eq!(unescape_meilisearch(&meilisearch::quote(value)), value);
    let lake = literal::string(value).expect("a value without NUL is a lake literal");
    assert_eq!(unescape_lake(&lake), value);
    let bound = literal::bind("a = ? AND b = ?", &[text_of(value), FilterValue::Int(7)])
        .expect("two placeholders take two parameters");
    assert_eq!(bound, format!("a = {lake} AND b = 7"));
    let extended = literal::bind(&format!("{bound} AND c = ?"), &[FilterValue::Int(9)]);
    assert_eq!(extended.ok(), Some(format!("{bound} AND c = 9")));
    let with_value = literal::bind(sql, &[text_of(value)]).is_ok();
    assert_eq!(
        with_value,
        literal::bind(sql, &[FilterValue::Int(1)]).is_ok()
    );
    match typesense::quote(value) {
        Ok(quoted) => {
            assert_eq!(quoted, format!("`{value}`"));
            true
        }
        Err(_) => {
            assert!(value.contains('`'));
            false
        }
    }
}

fn text_of(value: &str) -> FilterValue {
    FilterValue::Text(value.to_owned())
}

/// 反转义 `"..."`：反斜杠后只能跟反斜杠或双引号，未转义的双引号只能是首尾两个。
fn unescape_meilisearch(quoted: &str) -> String {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("a Meilisearch string is wrapped in double quotes");
    let mut text = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        match character {
            '\\' => match chars.next() {
                Some(escaped @ ('\\' | '"')) => text.push(escaped),
                other => panic!("dangling escape before {other:?} in {quoted}"),
            },
            '"' => panic!("an unescaped quote ends the string early: {quoted}"),
            other => text.push(other),
        }
    }
    text
}

/// 反转义 `'...'`：单引号只能成对出现，反斜杠只能成对出现。
fn unescape_lake(quoted: &str) -> String {
    let inner = quoted
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .expect("a lake string is wrapped in single quotes");
    let mut text = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        match character {
            '\'' | '\\' => {
                assert_eq!(
                    chars.next(),
                    Some(character),
                    "unpaired {character:?} in {quoted}"
                );
                text.push(character);
            }
            other => text.push(other),
        }
    }
    text
}

/// 合法种子：带运算符、引号、反斜杠、Unicode 与占位符的值和原始 SQL；最后一个含反引号，只走 Typesense 的拒绝分支。
pub fn seeds() -> Vec<Vec<u8>> {
    [
        "Jo*\0SELECT ? FROM t",
        "O'Reilly \\ \"x\" ?\0a = '?' AND b = ?",
        "全文搜索 ü 𠀀\0-- ?\nSELECT ?",
        "!=x && y:>3 || (z)\0/* ? */ SELECT \"?\", `?`, ?",
        "\\'; DROP TABLE t; --\0SELECT 'it''s ?', ?",
        "a`b\0SELECT ?",
    ]
    .into_iter()
    .map(|seed| seed.as_bytes().to_vec())
    .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_seed_round_trips_and_a_backtick_is_refused() {
        let mut seeds = super::seeds();
        let backtick = seeds.pop().expect("the backtick seed");
        assert!(!super::filter_literal(&backtick));
        for seed in seeds {
            assert!(super::filter_literal(&seed), "{seed:?}");
        }
        assert!(!super::filter_literal(b"\xff"));
    }
}
