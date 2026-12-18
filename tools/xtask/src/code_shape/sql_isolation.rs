use super::request_context::prod_code_lines;
use std::path::Path;

/// TiDB Cloud Essential 拒绝事务级 `SET TRANSACTION ...`（ERROR 1227, 需 RESTRICTED_VARIABLES_ADMIN）；
/// 生产代码中禁用原始 `SET TRANSACTION`、`begin_with_config`/`transaction_with_config` 传非 `None` 隔离级别、`TransactionOptions::isolation_level`、`IsolationLevel::ReadCommitted` 及 mysql/tidb 驱动中的 `IsolationLevel::`。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if !(normalized.starts_with("crates/") || normalized.starts_with("examples/"))
        || super::is_test_file(path)
    {
        return Vec::new();
    }
    let is_mysql_or_tidb_driver =
        normalized.ends_with("/mysql.rs") || normalized.ends_with("/tidb.rs");
    let allows_pg_snapshot_options = normalized == "crates/plugins/src/rollups/snapshot/mod.rs";
    let allows_preset_rc_match =
        normalized == "crates/plugins/src/seaorm/connection/transaction/mod.rs";
    let mut failures = Vec::new();
    for (line_number, code) in prod_code_lines(lines) {
        if contains_raw_set_transaction(code) {
            failures.push(format!(
                "{}:{line_number}: forbidden `SET TRANSACTION` in production Rust (rejected by TiDB Cloud Essential with ERROR 1227; use `SET SESSION ...` or default isolation)",
                path.display()
            ));
        }
        if !allows_pg_snapshot_options && sets_config_isolation_level(code) {
            failures.push(format!(
                "{}:{line_number}: forbidden transaction isolation level override in production Rust (emits `SET TRANSACTION ISOLATION LEVEL`, rejected by TiDB Cloud Essential with ERROR 1227; use `begin_transaction` / `transaction` / `db.begin()`)",
                path.display()
            ));
        }
        if !allows_preset_rc_match && code.contains("IsolationLevel::ReadCommitted") {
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

/// 折叠空白后检测非 `SET SESSION` 的事务级 `SET TRANSACTION`（含 `ISOLATION LEVEL` / `READ ONLY` / `READ WRITE`）。
fn contains_raw_set_transaction(code: &str) -> bool {
    let collapsed: String = code
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    collapsed.contains("SET TRANSACTION")
}

/// 检测通过 SeaORM API 传入非 `None` 事务隔离级别（`begin_with_config(Some(...))`、`transaction_with_config(Some(...))`、`isolation_level: Some(...)`）。
fn sets_config_isolation_level(code: &str) -> bool {
    let compact: String = code.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.contains("begin_with_config(Some(")
        || compact.contains("transaction_with_config(Some(")
        || compact.contains("isolation_level:Some(")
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
            "    let _ = \"SET   TRANSACTION   READ ONLY\";",
            "}",
        ];
        let found = failures(
            Path::new("crates/plugins/src/auth/stateful/store/sql/write.rs"),
            &lines,
        );
        assert_eq!(found.len(), 3, "{found:?}");
    }

    #[test]
    fn allows_set_session_and_rejects_begin_with_config_isolation_level() {
        let lines = [
            "fn ok() {",
            "    let _ = \"SET SESSION transaction_isolation = 'READ-COMMITTED'\";",
            "    let _ = \"SET SESSION tidb_snapshot = ''\";",
            "    let _ = db.begin_with_config(None, Some(AccessMode::ReadOnly));",
            "}",
            "fn bad() {",
            "    let _ = db.begin_with_config(Some(IsolationLevel::RepeatableRead), None);",
            "    let _ = db.transaction_with_config(Some(iso), None, work);",
            "    let _ = TransactionOptions { isolation_level: Some(iso), ..Default::default() };",
            "}",
        ];
        let found = failures(Path::new("examples/demo/src/main.rs"), &lines);
        assert_eq!(found.len(), 3, "{found:?}");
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

    #[test]
    fn allows_preset_rc_match_in_seaorm_transaction_elision_only() {
        let lines = [
            "fn check(options: TransactionOptions) -> bool {",
            "    options.isolation_level == Some(IsolationLevel::ReadCommitted)",
            "}",
        ];
        let allowed = failures(
            Path::new("crates/plugins/src/seaorm/connection/transaction/mod.rs"),
            &lines,
        );
        assert!(allowed.is_empty(), "{allowed:?}");
    }
}
