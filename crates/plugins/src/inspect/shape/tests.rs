use super::{MAX_SQL_BYTES, statement_shape};
use kxed_core::audit::SqlDialect;

fn shapes(dialect: Option<SqlDialect>, cases: &[(&str, &str)]) {
    for (sql, shape) in cases {
        assert_eq!(statement_shape(sql, dialect), *shape, "{dialect:?}: {sql}");
    }
}

#[test]
fn literals_become_placeholders_and_identifiers_stay() {
    shapes(
        Some(SqlDialect::Postgres),
        &[
            (
                "SELECT \"users\".\"id\" FROM \"users\" WHERE \"users\".\"id\" = $1 LIMIT $2",
                "SELECT \"users\".\"id\" FROM \"users\" WHERE \"users\".\"id\" = $1 LIMIT $2",
            ),
            (
                "select * from t1 where name = 'O''Brien' and token = E'secret\\'s' and n > 42.5",
                "select * from t1 where name = ? and token = ? and n > ?",
            ),
            (
                "UPDATE a SET b = x'ff', c = $$raw$$, d = $body$x $$ y$body$ -- 'secret'\nWHERE e = $1",
                "UPDATE a SET b = ?, c = ?, d = ? WHERE e = $1",
            ),
            (
                "SELECT /* user 7 */  col_2\n\tFROM t",
                "SELECT col_2 FROM t",
            ),
            ("SELECT 'unterminated", "SELECT ?"),
            ("SELECT U&'d\\0061t' AS u", "SELECT ? AS u"),
            (
                "SELECT data #>> '{secret}' FROM t",
                "SELECT data #>> ? FROM t",
            ),
        ],
    );
}

/// PostgreSQL 与 SQLite 普通字符串反斜杠不转义；MySQL 因可能开启 `NO_BACKSLASH_ESCAPES`，反斜杠边界不可静态判定而安全截断。
#[test]
fn backslashes_follow_the_dialect() {
    let sql = "SELECT 'C:\\', 'secret value' FROM t";
    for dialect in [Some(SqlDialect::Postgres), Some(SqlDialect::Sqlite)] {
        shapes(dialect, &[(sql, "SELECT ?, ? FROM t")]);
    }
    shapes(
        Some(SqlDialect::MySql),
        &[
            (
                "SELECT * FROM t WHERE a = 'a\\'secret b' AND c = \"x\\\"secret y\"",
                "SELECT * FROM t WHERE a = ? ...",
            ),
            (
                "SELECT * FROM t WHERE a = 'C:\\', 'secret value'",
                "SELECT * FROM t WHERE a = ? ...",
            ),
            (
                "SELECT * FROM t WHERE c = \"x\\\"secret y\" AND d = 'plain'",
                "SELECT * FROM t WHERE c = ? ...",
            ),
            (
                "SELECT `col` FROM `t` WHERE n = \"secret\" AND m = 'ok'",
                "SELECT `col` FROM `t` WHERE n = ? AND m = ?",
            ),
        ],
    );
}

/// MySQL 与 Unknown 识别 `#` 行注释；嵌套块注释 `/* /* */ */` 跟踪深度直至最外层闭合，不提前吐出内部秘密。
#[test]
fn hash_line_comments_and_nested_block_comments_drop_secrets() {
    for dialect in [Some(SqlDialect::MySql), Some(SqlDialect::TiDb), None] {
        shapes(
            dialect,
            &[
                (
                    "SELECT id FROM users # ' inline secret = hunter2\nWHERE active = 1",
                    "SELECT id FROM users WHERE active = ?",
                ),
                (
                    "SELECT id FROM users # trailing secret",
                    "SELECT id FROM users",
                ),
            ],
        );
    }
    for dialect in [
        Some(SqlDialect::Postgres),
        Some(SqlDialect::MySql),
        Some(SqlDialect::TiDb),
        Some(SqlDialect::Sqlite),
        None,
    ] {
        shapes(
            dialect,
            &[
                (
                    "SELECT /* outer /* inner */ SECRET_TOKEN */ col FROM t",
                    "SELECT col FROM t",
                ),
                (
                    "SELECT /* outer /* inner */ unclosed SECRET_TOKEN",
                    "SELECT",
                ),
            ],
        );
    }
}

/// 方言未知时双引号内容按字面量处理；字面量里出现反斜杠时边界读不准，其后整段不记。
#[test]
fn an_unknown_dialect_redacts_what_it_cannot_delimit() {
    shapes(
        None,
        &[
            ("SELECT \"secret\" FROM t", "SELECT ? FROM t"),
            ("SELECT 'a\\'secret b' FROM t WHERE x = 'y'", "SELECT ? ..."),
            ("SELECT 'C:\\', 'secret value' FROM t", "SELECT ? ..."),
            (
                "SELECT E'a\\'secret b', 'plain' FROM t",
                "SELECT ?, ? FROM t",
            ),
        ],
    );
    assert_eq!(
        SqlDialect::from_backend_name("mysql"),
        Some(SqlDialect::MySql)
    );
    assert_eq!(SqlDialect::from_backend_name("oracle"), None);
}

#[test]
fn long_statements_are_cut_on_a_character_boundary() {
    let sql = format!("SELECT {}", "列".repeat(MAX_SQL_BYTES));
    let shape = statement_shape(&sql, Some(SqlDialect::Postgres));
    assert!(shape.ends_with(" ..."), "{shape}");
    assert!(shape.len() <= MAX_SQL_BYTES + 4, "{}", shape.len());
}
