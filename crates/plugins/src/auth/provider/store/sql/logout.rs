use super::clients::{from_json, to_json};
use super::{next_snowflake_id, row_ts, ts_val, unavailable};
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, OAuthProviderError, OAuthProviderTables,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};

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
             extra_claims_json, status, attempts, next_attempt_at, last_error) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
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
             WHERE status = 'pending' AND next_attempt_at <= ? AND deleted_at IS NULL \
             ORDER BY next_attempt_at ASC LIMIT ?"
        ),
        vec![ts_val(now), Value::from(limit as i64)],
    );
    let rows = db.query_all_raw(query).await.map_err(unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let status_raw: String = row.try_get("", "status").map_err(unavailable)?;
        let status = LogoutDeliveryStatus::parse(&status_raw)
            .ok_or_else(|| OAuthProviderError::storage_unavailable("unknown logout status"))?;
        out.push(LogoutDeliveryJob {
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
            next_attempt_at: row_ts(&row, "next_attempt_at")?,
            last_error: row.try_get("", "last_error").map_err(unavailable)?,
        });
    }
    Ok(out)
}

pub(super) async fn update_logout(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    jti: &str,
    status: LogoutDeliveryStatus,
    attempts: u32,
    next_attempt_at: i64,
    last_error: Option<&str>,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.logout_deliveries;
    let err = last_error.map(|s| crate::seaorm::sql::bounded_text(s, 512));
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {table} SET status = ?, attempts = ?, next_attempt_at = ?, last_error = ?, \
             updated_at = ? WHERE jti = ?"
        ),
        vec![
            Value::from(status.as_str().to_owned()),
            Value::from(attempts as i32),
            ts_val(next_attempt_at),
            Value::from(err),
            ts_val(next_attempt_at),
            Value::from(jti.to_owned()),
        ],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn purge_expired(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    before: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let mut total = 0_u64;
    for table in [&tables.auth_codes, &tables.tokens, &tables.device_codes] {
        let stmt = statement(
            backend,
            &format!("DELETE FROM {table} WHERE expires_at < ?"),
            vec![ts_val(before)],
        );
        total += db
            .execute_raw(stmt)
            .await
            .map_err(unavailable)?
            .rows_affected();
    }
    Ok(total)
}
