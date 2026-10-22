//! 语句形状：SeaORM 交来的 SQL 已是占位符形式，手写 SQL 里内联的字面量仍可能带用户数据，记录前一律换成 `?`。

use std::iter::Peekable;
use std::str::Chars;

pub(crate) const MAX_SQL_BYTES: usize = 1024;
const TRUNCATED: &str = " ...";

/// 单引号字符串（含 `E'..'`、`X'..'` 这类前缀）、`$$..$$` 与不属于标识符的数字换成 `?`；注释去掉；`$1`、`?` 占位符与
/// 双引号、反引号标识符保留；连续空白合并成一个空格。结果超过 1024 字节时截断并以 ` ...` 结尾。
pub(crate) fn statement_shape(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len().min(MAX_SQL_BYTES + TRUNCATED.len()));
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if out.len() >= MAX_SQL_BYTES {
            truncate(&mut out);
            return out;
        }
        match c {
            '\'' => {
                drop_literal_prefix(&mut out);
                skip_quoted(&mut chars);
                out.push('?');
            }
            '"' | '`' => copy_quoted(&mut chars, &mut out, c),
            '$' if chars.peek() == Some(&'$') => {
                chars.next();
                skip_dollar_quoted(&mut chars);
                out.push('?');
            }
            '$' if chars.peek().is_some_and(char::is_ascii_digit) => {
                out.push('$');
                while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                    out.push(digit);
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
                space(&mut out);
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for skipped in chars.by_ref() {
                    if star && skipped == '/' {
                        break;
                    }
                    star = skipped == '*';
                }
                space(&mut out);
            }
            c if c.is_whitespace() => space(&mut out),
            c if c.is_ascii_digit() && !out.chars().next_back().is_some_and(identifier) => {
                while chars
                    .next_if(|next| next.is_ascii_alphanumeric() || *next == '.' || *next == '_')
                    .is_some()
                {}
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

/// `E'..'`、`X'..'`、`N'..'`、`B'..'`、`U&'..'` 的前缀属于字面量，一并去掉。
fn drop_literal_prefix(out: &mut String) {
    let mut tail = out.chars().rev();
    let (last, before) = (tail.next(), tail.next());
    let prefix = last.is_some_and(|c| "eExXnNbB&".contains(c));
    if prefix && !before.is_some_and(identifier) {
        out.pop();
        if out.ends_with(['u', 'U']) {
            out.pop();
        }
    }
}

fn skip_quoted(chars: &mut Peekable<Chars<'_>>) {
    while let Some(c) = chars.next() {
        if c == '\'' && chars.next_if_eq(&'\'').is_none() {
            return;
        }
    }
}

fn copy_quoted(chars: &mut Peekable<Chars<'_>>, out: &mut String, quote: char) {
    out.push(quote);
    for c in chars.by_ref() {
        out.push(c);
        if c == quote {
            return;
        }
    }
}

fn skip_dollar_quoted(chars: &mut Peekable<Chars<'_>>) {
    while let Some(c) = chars.next() {
        if c == '$' && chars.next_if_eq(&'$').is_some() {
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::{statement_shape, MAX_SQL_BYTES};

    #[test]
    fn literals_become_placeholders_and_identifiers_stay() {
        let cases = [
            (
                "SELECT \"users\".\"id\" FROM \"users\" WHERE \"users\".\"id\" = $1 LIMIT $2",
                "SELECT \"users\".\"id\" FROM \"users\" WHERE \"users\".\"id\" = $1 LIMIT $2",
            ),
            (
                "select * from t1 where name = 'O''Brien' and token = E'secret\\n' and n > 42.5",
                "select * from t1 where name = ? and token = ? and n > ?",
            ),
            (
                "UPDATE `a` SET b = x'ff', c = $$raw$$ -- 'secret'\nWHERE d = ?",
                "UPDATE `a` SET b = ?, c = ? WHERE d = ?",
            ),
            (
                "SELECT /* user 7 */  col_2\n\tFROM t",
                "SELECT col_2 FROM t",
            ),
            ("SELECT 'unterminated", "SELECT ?"),
        ];
        for (sql, shape) in cases {
            assert_eq!(statement_shape(sql), shape, "{sql}");
        }
    }

    #[test]
    fn long_statements_are_cut_on_a_character_boundary() {
        let sql = format!("SELECT {}", "列".repeat(MAX_SQL_BYTES));
        let shape = statement_shape(&sql);
        assert!(shape.ends_with(" ..."), "{shape}");
        assert!(shape.len() <= MAX_SQL_BYTES + 4, "{}", shape.len());
    }
}
