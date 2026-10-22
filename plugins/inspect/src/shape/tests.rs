use super::{statement_shape, Dialect, MAX_SQL_BYTES};

fn shapes(dialect: Dialect, cases: &[(&str, &str)]) {
    for (sql, shape) in cases {
        assert_eq!(statement_shape(sql, dialect), *shape, "{dialect:?}: {sql}");
    }
}

#[test]
fn literals_become_placeholders_and_identifiers_stay() {
    shapes(
        Dialect::Postgres,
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
            ("SELECT /* user 7 */  col_2\n\tFROM t", "SELECT col_2 FROM t"),
            ("SELECT 'unterminated", "SELECT ?"),
            ("SELECT U&'d\\0061t' AS u", "SELECT ? AS u"),
        ],
    );
}

/// PostgreSQL 与 SQLite 的普通字符串里反斜杠不转义：`'C:\'` 到第二个引号就结束，后面的 `'secret'` 是另一个字面量。
#[test]
fn backslashes_follow_the_dialect() {
    let sql = "SELECT 'C:\\', 'secret value' FROM t";
    for dialect in [Dialect::Postgres, Dialect::Sqlite] {
        shapes(dialect, &[(sql, "SELECT ?, ? FROM t")]);
    }
    shapes(
        Dialect::MySql,
        &[
            (
                "SELECT * FROM t WHERE a = 'a\\'secret b' AND c = \"x\\\"secret y\"",
                "SELECT * FROM t WHERE a = ? AND c = ?",
            ),
            (
                "SELECT `col` FROM `t` WHERE n = \"secret\"",
                "SELECT `col` FROM `t` WHERE n = ?",
            ),
        ],
    );
}

/// 方言未知时双引号内容按字面量处理；字面量里出现反斜杠时边界读不准，其后整段不记。
#[test]
fn an_unknown_dialect_redacts_what_it_cannot_delimit() {
    shapes(
        Dialect::Unknown,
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
    assert_eq!(Dialect::of("mysql"), Dialect::MySql);
    assert_eq!(Dialect::of("oracle"), Dialect::Unknown);
}

#[test]
fn long_statements_are_cut_on_a_character_boundary() {
    let sql = format!("SELECT {}", "列".repeat(MAX_SQL_BYTES));
    let shape = statement_shape(&sql, Dialect::Postgres);
    assert!(shape.ends_with(" ..."), "{shape}");
    assert!(shape.len() <= MAX_SQL_BYTES + 4, "{}", shape.len());
}
