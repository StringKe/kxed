use super::TiDbMigrationTarget;
use crate::seaorm::connection::dialect::detect;
use kxed_core::audit::SqlDialect;
use kxed_core::database::validate_table_name;
use sea_orm::sqlx::error::DatabaseError;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, RuntimeErr, SqlxError, Statement};

/// TiDB `pkg/ddl/executor.go` 在 TiFlash 节点不足或未部署时返回的 wire 错误号（`HY000` / `ErrUnknown`）。
const TIDB_ERR_UNKNOWN: u16 = 1105;
/// TiDB 结构化 DDL 不支持错误号（`ErrUnsupportedDDLOperation`）。
const TIDB_ERR_UNSUPPORTED_DDL: u16 = 8200;

/// [`ensure_tiflash_replica`] 的执行结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TiFlashOutcome {
    /// 已在 TiDB 集群幂等执行 `ALTER TABLE <table> SET TIFLASH REPLICA <n>`，
    /// 且经 `information_schema.tiflash_replica` 读回确认生效；`replicas` 为服务端实际生效的 `REPLICA_COUNT`
    /// （例如 TiDB Cloud Starter/Essential 上传入 `1` 会被自动调整为 `2`）。
    Applied { replicas: u8 },
    /// 当前连接非 TiDB（SQLite / PostgreSQL / MySQL），安全跳过。
    SkippedUnsupportedDialect,
    /// 当前 TiDB 集群无可用 TiFlash 节点或请求副本数超过可用节点（按 TiDB 真实错误码 `1105`/`8200` 判定），安全跳过。
    SkippedNoTiFlashNodes,
}

/// 幂等开启（或设为 `0` 关闭）指定表的 TiFlash 列存副本。
/// - 非 TiDB 连接（SQLite / PostgreSQL / MySQL）：直接返回 `Ok(TiFlashOutcome::SkippedUnsupportedDialect)`；
/// - TiDB 方言下不依赖 `information_schema.CLUSTER_INFO`（TiDB Cloud Starter / Essential 不支持该系统表），
///   直接执行 `ALTER TABLE \`<table>\` SET TIFLASH REPLICA <replicas>`：
///   - 若服务端返回 TiFlash 不可用/节点不足错误码（`1105` / `8200`），记录 info 日志并返回 `Ok(TiFlashOutcome::SkippedNoTiFlashNodes)`；
///   - 其余所有错误（表不存在 `1146`、权限不足 `1142`、语法错误 `1064`、连接/超时等）原样向上返回 `Err`；
/// - DDL 执行成功后查询 `information_schema.tiflash_replica` 读回真实 `REPLICA_COUNT`，以读回值构造 `TiFlashOutcome::Applied { replicas }`。
///
/// 支持直接传入 `&SchemaManager`、`&DatabaseConnection` 或 `&DatabaseTransaction`。
pub async fn ensure_tiflash_replica<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table_name: &str,
    replicas: u8,
) -> Result<TiFlashOutcome, DbErr> {
    validate_table_name(table_name)
        .map_err(|err| DbErr::Custom(format!("invalid TiFlash table name: {err}")))?;
    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    if dialect != SqlDialect::TiDb {
        return Ok(TiFlashOutcome::SkippedUnsupportedDialect);
    }

    let sql = format!("ALTER TABLE `{table_name}` SET TIFLASH REPLICA {replicas}");
    if let Err(err) = conn.execute_unprepared(&sql).await {
        if is_tiflash_unavailable_error(&err) {
            tracing::info!(
                target: "kxed::seaorm::tidb",
                table = table_name,
                requested_replicas = replicas,
                code = extract_tidb_error_number(&err),
                "skipping TiFlash replica: TiDB reported no available TiFlash nodes"
            );
            return Ok(TiFlashOutcome::SkippedNoTiFlashNodes);
        }
        return Err(err);
    }

    let effective = readback_replica_count(conn, table_name).await?;
    if replicas == 0 {
        let applied = effective.unwrap_or(0);
        tracing::info!(
            target: "kxed::seaorm::tidb",
            table = table_name,
            replicas = applied,
            "cleared TiFlash replica setting"
        );
        return Ok(TiFlashOutcome::Applied { replicas: applied });
    }

    match effective {
        Some(count) if count > 0 => {
            tracing::info!(
                target: "kxed::seaorm::tidb",
                table = table_name,
                requested_replicas = replicas,
                effective_replicas = count,
                "applied TiFlash replica setting"
            );
            Ok(TiFlashOutcome::Applied { replicas: count })
        }
        _ => Err(DbErr::Custom(format!(
            "TiFlash replica for table `{table_name}` did not take effect: information_schema.tiflash_replica returned no active REPLICA_COUNT"
        ))),
    }
}

async fn readback_replica_count(
    conn: &impl ConnectionTrait,
    table_name: &str,
) -> Result<Option<u8>, DbErr> {
    let query = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT REPLICA_COUNT FROM information_schema.tiflash_replica WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
        vec![table_name.into()],
    );
    let Some(row) = conn.query_one_raw(query).await? else {
        return Ok(None);
    };
    let count = row
        .try_get::<i64>("", "REPLICA_COUNT")
        .or_else(|_| row.try_get::<i64>("", "replica_count"))
        .or_else(|_| row.try_get_by_index::<i64>(0))?;
    if count < 0 {
        return Err(DbErr::Custom(format!(
            "information_schema.tiflash_replica returned negative REPLICA_COUNT: {count}"
        )));
    }
    Ok(Some(u8::try_from(count).unwrap_or(u8::MAX)))
}

pub(super) fn is_tiflash_unavailable_error(error: &DbErr) -> bool {
    matches!(
        extract_tidb_error_number(error),
        Some(TIDB_ERR_UNKNOWN | TIDB_ERR_UNSUPPORTED_DDL)
    )
}

/// 从 `DbErr` 提取 MySQL/TiDB 服务端数字错误码：
/// 优先读取 `DatabaseError::code()`（sqlx-mysql 返回纯数字串如 `"1105"`），
/// 否则按 `kxed-core` 的 `cause.rs` 约定解析 Display 前缀 `{number} ({sqlstate}): ` 或 `{number}: `。
pub(super) fn extract_tidb_error_number(error: &DbErr) -> Option<u16> {
    let runtime = match error {
        DbErr::Exec(runtime) | DbErr::Query(runtime) | DbErr::Conn(runtime) => runtime,
        _ => return None,
    };
    let RuntimeErr::SqlxError(sqlx_err) = runtime else {
        return None;
    };
    let SqlxError::Database(db_err) = sqlx_err.as_ref() else {
        return None;
    };
    mysql_error_number(&**db_err)
}

fn mysql_error_number(error: &dyn DatabaseError) -> Option<u16> {
    let code = error.code();
    if let Some(code_str) = code.as_deref() {
        if !code_str.is_empty() && code_str.bytes().all(|b| b.is_ascii_digit()) {
            return code_str.parse::<u16>().ok();
        }
    }
    let text = error.to_string();
    let end = text.find(|c: char| !c.is_ascii_digit())?;
    let expected = match code.as_deref() {
        Some(sqlstate) => format!(" ({sqlstate}): "),
        None => ": ".to_owned(),
    };
    (end > 0 && text[end..].starts_with(&expected))
        .then(|| text[..end].parse::<u16>().ok())
        .flatten()
}
