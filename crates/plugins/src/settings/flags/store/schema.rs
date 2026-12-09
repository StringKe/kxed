use crate::seaorm::SqlDialect;
use crate::settings::flags::{MAX_FEATURE_NAME_BYTES, MAX_SCOPE_BYTES};

pub(crate) fn create_features_statement(dialect: SqlDialect, table: &str) -> String {
    let options = crate::seaorm::sql::table_options(dialect);
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (feature VARCHAR({MAX_FEATURE_NAME_BYTES}) NOT NULL, \
         scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL, active INT NOT NULL, updated_at BIGINT NOT NULL, \
         PRIMARY KEY (feature, scope)){options}"
    )
}

pub(crate) fn create_write_lock_statements(dialect: SqlDialect, lock_table: &str) -> [String; 2] {
    let options = crate::seaorm::sql::table_options(dialect);
    let create = format!(
        "CREATE TABLE IF NOT EXISTS {lock_table} (id INT NOT NULL PRIMARY KEY, revision INT NOT NULL){options}"
    );
    let conflict = if dialect.is_mysql_family() {
        "ON DUPLICATE KEY UPDATE id = VALUES(id)"
    } else {
        "ON CONFLICT (id) DO NOTHING"
    };
    let seed = format!("INSERT INTO {lock_table} (id, revision) VALUES (1, 0) {conflict}");
    [create, seed]
}

#[cfg(test)]
mod tests {
    use super::{create_features_statement, create_write_lock_statements};
    use crate::seaorm::SqlDialect;

    /// 列宽与公开上限相同；只有 MySQL 族带字符集与按字节比较的排序规则。
    #[test]
    fn the_table_holds_the_longest_name_and_scope() {
        for dialect in [
            SqlDialect::Postgres,
            SqlDialect::Sqlite,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let statement = create_features_statement(dialect, "kxed_features");
            assert!(
                statement.contains("feature VARCHAR(64) NOT NULL"),
                "{statement}"
            );
            assert!(
                statement.contains("scope VARCHAR(321) NOT NULL"),
                "{statement}"
            );
            assert_eq!(
                statement.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
            let lock_stmts = create_write_lock_statements(dialect, "custom_write_lock");
            assert!(lock_stmts[0].contains("custom_write_lock"));
            assert!(lock_stmts[1].contains("custom_write_lock"));
        }
    }
}
