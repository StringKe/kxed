use super::NAME_BYTES;
use crate::seaorm::SqlDialect;
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::settings::comments::SETTINGS_TABLE_COMMENT;

pub(crate) fn create_settings_statement(dialect: SqlDialect, table: &str) -> String {
    let options = crate::seaorm::sql::table_options(dialect);
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (name VARCHAR({NAME_BYTES}) NOT NULL{}, \
         payload TEXT NOT NULL{}, version BIGINT NOT NULL{}, updated_at BIGINT NOT NULL{}, \
         PRIMARY KEY (name)){options}{}",
        column_comment(dialect, "设置组名称，主键"),
        column_comment(dialect, "设置组 JSON 内容"),
        column_comment(dialect, "乐观锁版本号，每次保存递增"),
        column_comment(dialect, "最近保存时刻，Unix 毫秒 UTC"),
        table_comment(dialect, SETTINGS_TABLE_COMMENT)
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
                statement.contains("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
    }
}
