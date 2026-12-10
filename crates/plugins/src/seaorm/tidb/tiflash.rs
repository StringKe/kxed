use super::TiDbMigrationTarget;
use crate::seaorm::connection::dialect::detect;
use kxed_core::audit::SqlDialect;
use kxed_core::database::validate_table_name;
use sea_orm::sqlx::error::DatabaseError;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, RuntimeErr, SqlxError, Statement};

/// TiDB `pkg/ddl/executor.go`（`checkTiFlashReplicaCount`）与 `pkg/ddl/partition.go`
/// 在 TiFlash 节点不足或未部署时返回的 wire 错误号（`ER_UNKNOWN_ERROR` / `HY000`）。
const TIDB_ERR_UNKNOWN: u16 = 1105;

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
    /// 当前 TiDB 集群无可用 TiFlash 节点或请求副本数超过可用节点
    ///（仅当错误码为 `1105` 且报文严格匹配 TiDB 源码固定格式
    /// `the tiflash replica count: <n> should be less than the total tiflash server count: <m>` 时判定），安全跳过。
    SkippedNoTiFlashNodes,
}

/// 幂等开启（或设为 `0` 关闭）指定表的 TiFlash 列存副本。
/// - 非 TiDB 连接（SQLite / PostgreSQL / MySQL）：直接返回 `Ok(TiFlashOutcome::SkippedUnsupportedDialect)`；
/// - TiDB 方言下不依赖 `information_schema.CLUSTER_INFO`（TiDB Cloud Starter / Essential 不支持该系统表），
///   直接执行 `ALTER TABLE \`<table>\` SET TIFLASH REPLICA <replicas>`：
///   - 仅当服务端返回 `1105` 且报文严格匹配 TiDB 源码固定错误（`pkg/ddl/executor.go`：`the tiflash replica count: %d should be less than the total tiflash server count: %d`）时，记录 info 日志并返回 `Ok(TiFlashOutcome::SkippedNoTiFlashNodes)`；
///   - 其余所有错误（其他原因的 `1105`、DDL 不支持 `8200`、表不存在 `1146`、权限不足 `1142`、语法错误 `1064`、连接/超时等）原样向上返回 `Err`；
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
    let Some((code, message)) = extract_tidb_error(error) else {
        return false;
    };
    code == TIDB_ERR_UNKNOWN && is_tiflash_replica_count_exceeded_message(message)
}

/// 从 `DbErr` 提取 MySQL/TiDB 服务端数字错误码。
pub(super) fn extract_tidb_error_number(error: &DbErr) -> Option<u16> {
    extract_tidb_error(error).map(|(code, _)| code)
}

/// 从 `DbErr` 提取 MySQL/TiDB 服务端数字错误码与原始服务端报文：
/// 优先读取 `DatabaseError::code()`（sqlx-mysql 返回纯数字串如 `"1105"`），
/// 否则按 `kxed-core` 的 `cause.rs` 约定解析 Display 前缀 `{number} ({sqlstate}): ` 或 `{number}: `。
fn extract_tidb_error(error: &DbErr) -> Option<(u16, &str)> {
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
    let code = mysql_error_number(&**db_err)?;
    Some((code, db_err.message()))
}

/// 严格匹配 TiDB 源码 `pkg/ddl/executor.go`（`checkTiFlashReplicaCount`）与 `pkg/ddl/partition.go` 中的固定报错格式：
/// `the tiflash replica count: %d should be less than the total tiflash server count: %d`。
fn is_tiflash_replica_count_exceeded_message(message: &str) -> bool {
    const PREFIX: &str = "the tiflash replica count: ";
    const MIDDLE: &str = " should be less than the total tiflash server count: ";
    let Some(pos) = message.find(PREFIX) else {
        return false;
    };
    let rest = &message[pos + PREFIX.len()..];
    let Some(mid_pos) = rest.find(MIDDLE) else {
        return false;
    };
    let requested = &rest[..mid_pos];
    let available_tail = &rest[mid_pos + MIDDLE.len()..];
    let available_len = available_tail
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let available = &available_tail[..available_len];
    !requested.is_empty()
        && requested.bytes().all(|b| b.is_ascii_digit())
        && !available.is_empty()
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
