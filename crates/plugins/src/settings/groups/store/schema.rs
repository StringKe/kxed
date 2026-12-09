use super::NAME_BYTES;
use crate::seaorm::SqlDialect;

pub(crate) fn create_settings_statement(dialect: SqlDialect, table: &str) -> String {
    let options = crate::seaorm::sql::table_options(dialect);
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (name VARCHAR({NAME_BYTES}) NOT NULL, \
         payload TEXT NOT NULL, version BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
         PRIMARY KEY (name)){options}"
    )
}

#[cfg(test)]
mod tests {
    use super::create_settings_statement;
    use crate::seaorm::SqlDialect;

    /// 只有 MySQL 族带字符集与按字节比较的排序规则。
    #[test]
    fn the_table_holds_the_longest_group_name() {
        for dialect in [
            SqlDialect::Postgres,
            SqlDialect::Sqlite,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let statement = create_settings_statement(dialect, "kxed_settings");
            assert!(
                statement.contains("name VARCHAR(64) NOT NULL"),
                "{statement}"
            );
            assert_eq!(
                statement.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
    }
}
