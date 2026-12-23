use super::clients::{from_json, to_json};
use super::{next_snowflake_id, row_ts, ts_val, unavailable};
use crate::auth::provider::store::FINISHED_LOGOUT_RETENTION_SECS;
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, OAuthProviderError, OAuthProviderTables,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, TransactionTrait, Value};

const DEFAULT_PURGE_BATCH_LIMIT: usize = 500;
const MAX_PURGE_BATCHES_PER_CALL: usize = 20;

pub(super) async fn enqueue_logout(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    job: LogoutDeliveryJob,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.logout_deliveries;
    let stmt = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, jti, client_id, backchannel_logout_uri, subject, sid, \
             extra_claims_json, status, attempts, next_attempt_at, lease_owner, lease_until, \
             last_error) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(job.jti),
            Value::from(job.client_id),
            Value::from(job.backchannel_logout_uri),
            Value::from(job.subject),
            Value::from(job.sid),
            Value::from(to_json(&job.extra_claims)?),
            Value::from(job.status.as_str().to_owned()),
            Value::from(job.attempts as i32),
            ts_val(job.next_attempt_at),
            Value::from(job.last_error),
        ],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

fn decode_logout_row(row: &QueryResult) -> Result<LogoutDeliveryJob, OAuthProviderError> {
    let status_raw: String = row.try_get("", "status").map_err(unavailable)?;
    let status = LogoutDeliveryStatus::parse(&status_raw)
        .ok_or_else(|| OAuthProviderError::storage_unavailable("unknown logout status"))?;
    Ok(LogoutDeliveryJob {
        jti: row.try_get("", "jti").map_err(unavailable)?,
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        backchannel_logout_uri: row
            .try_get("", "backchannel_logout_uri")
            .map_err(unavailable)?,
        subject: row.try_get("", "subject").map_err(unavailable)?,
        sid: row.try_get("", "sid").map_err(unavailable)?,
        extra_claims: from_json(
            &row.try_get::<String>("", "extra_claims_json")
                .map_err(unavailable)?,
        )?,
        status,
        attempts: row.try_get::<i32>("", "attempts").map_err(unavailable)? as u32,
        next_attempt_at: row_ts(row, "next_attempt_at")?,
        last_error: row.try_get("", "last_error").map_err(unavailable)?,
    })
}

pub(super) async fn due_logouts(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    now: i64,
    limit: usize,
) -> Result<Vec<LogoutDeliveryJob>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.logout_deliveries;
    let query = statement(
        backend,
        &format!(
            "SELECT jti, client_id, backchannel_logout_uri, subject, sid, extra_claims_json, \
             status, attempts, next_attempt_at, last_error FROM {table} \
             WHERE status = 'pending' AND next_attempt_at <= ? \
             AND (lease_until IS NULL OR lease_until <= ?) AND deleted_at IS NULL \
             ORDER BY next_attempt_at ASC LIMIT ?"
        ),
        vec![ts_val(now), ts_val(now), Value::from(limit as i64)],
    );
    let rows = db.query_all_raw(query).await.map_err(unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(decode_logout_row(&row)?);
    }
    Ok(out)
}

/// 原子认领一批到期且未持有有效租约的投递任务：逐条 CAS 更新 `lease_owner`/`lease_until`，消灭多实例并发重发。
pub(super) async fn claim_due_logouts(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    lease_owner: &str,
    now: i64,
    lease_until: i64,
    limit: usize,
) -> Result<Vec<LogoutDeliveryJob>, OAuthProviderError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let candidates = due_logouts(db, tables, now, limit).await?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let backend = db.get_database_backend();
    let table = &tables.logout_deliveries;
    let owner = crate::seaorm::sql::bounded_text(lease_owner, 128);
    let mut claimed = Vec::with_capacity(candidates.len());
    for job in candidates {
        let claim = statement(
            backend,
            &format!(
                "UPDATE {table} SET lease_owner = ?, lease_until = ?, updated_at = ? \
                 WHERE jti = ? AND status = 'pending' AND next_attempt_at <= ? \
                 AND (lease_until IS NULL OR lease_until <= ?) AND deleted_at IS NULL"
            ),
            vec![
                Value::from(owner.clone()),
                ts_val(lease_until),
                ts_val(now),
                Value::from(job.jti.clone()),
                ts_val(now),
                ts_val(now),
            ],
        );
        if db
            .execute_raw(claim)
            .await
            .map_err(unavailable)?
            .rows_affected()
            == 1
        {
            claimed.push(job);
        }
    }
    Ok(claimed)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn update_logout(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    jti: &str,
    lease_owner: &str,
    status: LogoutDeliveryStatus,
    attempts: u32,
    next_attempt_at: i64,
    last_error: Option<&str>,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.logout_deliveries;
    let err = last_error.map(|s| crate::seaorm::sql::bounded_text(s, 512));
    let owner = crate::seaorm::sql::bounded_text(lease_owner, 128);
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {table} SET status = ?, attempts = ?, next_attempt_at = ?, last_error = ?, \
             lease_owner = NULL, lease_until = NULL, updated_at = ? \
             WHERE jti = ? AND lease_owner = ?"
        ),
        vec![
            Value::from(status.as_str().to_owned()),
            Value::from(attempts as i32),
            ts_val(next_attempt_at),
            Value::from(err),
            ts_val(next_attempt_at),
            Value::from(jti.to_owned()),
            Value::from(owner),
        ],
    );
    let updated = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(updated.rows_affected() == 1)
}

/// 短事务分批清理过期记录：每次仅按主键删除一批，避免无 LIMIT 的全表 DELETE 锁表。
pub(super) async fn purge_expired(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    before: i64,
) -> Result<u64, OAuthProviderError> {
    let mut total = 0_u64;
    for _ in 0..MAX_PURGE_BATCHES_PER_CALL {
        let deleted = purge_expired_batch(db, tables, before, DEFAULT_PURGE_BATCH_LIMIT).await?;
        total += deleted;
        if deleted == 0 {
            break;
        }
    }
    Ok(total)
}

/// 每张表在独立短事务中至多按主键删除 `batch_limit` 条过期记录与留存期满的已完结登出投递。
pub(super) async fn purge_expired_batch(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    before: i64,
    batch_limit: usize,
) -> Result<u64, OAuthProviderError> {
    let limit = batch_limit.clamp(1, DEFAULT_PURGE_BATCH_LIMIT);
    let mut total = 0_u64;
    for table in [&tables.auth_codes, &tables.tokens, &tables.device_codes] {
        total += purge_table_once(db, table, "expires_at < ?", before, limit).await?;
    }
    // 投递完结时 `next_attempt_at` 写的是完结时刻，条件走 `(status, next_attempt_at)` 索引。
    for finished in ["status = 'delivered'", "status = 'failed'"] {
        total += purge_table_once(
            db,
            &tables.logout_deliveries,
            &format!("{finished} AND next_attempt_at < ?"),
            before.saturating_sub(FINISHED_LOGOUT_RETENTION_SECS),
            limit,
        )
        .await?;
    }
    Ok(total)
}

/// 只看会过期的三张表，每张至多读一行；已完结的登出投递留得久，不用来判断清理有没有在跑。
pub(super) async fn has_expired(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    before: i64,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    for table in [&tables.auth_codes, &tables.tokens, &tables.device_codes] {
        let query = statement(
            backend,
            &format!("SELECT id FROM {table} WHERE expires_at < ? LIMIT 1"),
            vec![ts_val(before)],
        );
        if db
            .query_one_raw(query)
            .await
            .map_err(unavailable)?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn purge_table_once(
    db: &DatabaseConnection,
    table: &str,
    condition: &str,
    before: i64,
    limit: usize,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(unavailable)?;
    let select = statement(
        backend,
        &format!("SELECT id FROM {table} WHERE {condition} LIMIT ?"),
        vec![ts_val(before), Value::from(limit as i64)],
    );
    let rows = txn.query_all_raw(select).await.map_err(unavailable)?;
    if rows.is_empty() {
        txn.commit().await.map_err(unavailable)?;
        return Ok(0);
    }
    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        ids.push(row.try_get::<i64>("", "id").map_err(unavailable)?);
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    let params: Vec<Value> = ids.into_iter().map(Value::from).collect();
    let delete = statement(
        backend,
        &format!("DELETE FROM {table} WHERE id IN ({placeholders})"),
        params,
    );
    let affected = txn
        .execute_raw(delete)
        .await
        .map_err(unavailable)?
        .rows_affected();
    txn.commit().await.map_err(unavailable)?;
    Ok(affected)
}
