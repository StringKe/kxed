use super::request_context::prod_code_lines;
use std::path::Path;

/// TiDB Cloud Essential 拒绝 `SET TRANSACTION ISOLATION LEVEL`（ERROR 1227, 需 RESTRICTED_VARIABLES_ADMIN）；
/// 生产代码中禁用 `IsolationLevel::ReadCommitted`、原始 `SET TRANSACTION ISOLATION LEVEL` 及 mysql/tidb 驱动中的 `IsolationLevel::`。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if !normalized.starts_with("crates/") || super::is_test_file(path) {
        return Vec::new();
    }
    let is_mysql_or_tidb_driver =
        normalized.ends_with("/mysql.rs") || normalized.ends_with("/tidb.rs");
    let mut failures = Vec::new();
    for (line_number, code) in prod_code_lines(lines) {
        let upper = code.to_ascii_uppercase();
        if upper.contains("SET TRANSACTION ISOLATION LEVEL") {
            failures.push(format!(
                "{}:{line_number}: forbidden `SET TRANSACTION ISOLATION LEVEL` in production Rust (rejected by TiDB Cloud Essential with ERROR 1227)",
                path.display()
            ));
        }
        if code.contains("IsolationLevel::ReadCommitted") {
            failures.push(format!(
                "{}:{line_number}: forbidden `IsolationLevel::ReadCommitted` in production Rust (use `SELECT ... FOR UPDATE` current read instead)",
                path.display()
            ));
        }
        if is_mysql_or_tidb_driver && code.contains("IsolationLevel::") {
            failures.push(format!(
                "{}:{line_number}: MySQL/TiDB driver must not set transaction isolation level (defaults to REPEATABLE READ)",
                path.display()
            ));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::failures;
    use std::path::Path;

    #[test]
    fn rejects_read_committed_and_raw_set_transaction_in_production_code() {
        let lines = [
            "fn begin() {",
            "    let _ = IsolationLevel::ReadCommitted;",
            "    let _ = \"SET TRANSACTION ISOLATION LEVEL READ COMMITTED\";",
            "}",
        ];
        let found = failures(
            Path::new("crates/plugins/src/auth/stateful/store/sql/write.rs"),
            &lines,
        );
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn rejects_any_isolation_level_in_mysql_and_tidb_drivers() {
        let lines = ["fn iso() { let _ = IsolationLevel::RepeatableRead; }"];
        let mysql = failures(
            Path::new("crates/runtime/src/task/storage/sql/driver/mysql.rs"),
            &lines,
        );
        let tidb = failures(
            Path::new("crates/runtime/src/task/storage/sql/driver/tidb.rs"),
            &lines,
        );
        let pgsql = failures(
            Path::new("crates/runtime/src/task/storage/sql/driver/pgsql.rs"),
            &lines,
        );
        assert_eq!(mysql.len(), 1, "{mysql:?}");
        assert_eq!(tidb.len(), 1, "{tidb:?}");
        assert!(pgsql.is_empty(), "{pgsql:?}");
    }
}
