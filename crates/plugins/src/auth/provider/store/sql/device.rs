use super::clients::{from_json, to_json};
use super::{next_snowflake_id, opt_ts_val, row_opt_ts, row_ts, ts_val, unavailable};
use crate::auth::provider::{
    DeviceCodeStatus, DevicePollResult, OAuthProviderError, OAuthProviderTables, StoredDeviceCode,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, Value};

const SLOW_DOWN_INCREMENT_SECS: i64 = 5;

pub(super) async fn save_device_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    device: StoredDeviceCode,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.device_codes;
    let stmt = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, device_code_hash, user_code_hash, client_id, scope, status, \
             subject, sid, auth_time, acr, amr_json, tenant, interval_secs, last_polled_at, \
             expires_at, consumed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(device.device_code_hash),
            Value::from(device.user_code_hash),
            Value::from(device.client_id),
            Value::from(device.scope),
            Value::from(device.status.as_str().to_owned()),
            Value::from(device.subject),
            Value::from(device.sid),
            opt_ts_val(device.auth_time),
            Value::from(device.acr),
            Value::from(to_json(&device.amr)?),
            Value::from(device.tenant),
            Value::from(device.interval_secs as i64),
            opt_ts_val(device.last_polled_at),
            ts_val(device.expires_at),
            opt_ts_val(device.consumed_at),
        ],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn find_device_by_user_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    user_code_hash: &str,
) -> Result<Option<StoredDeviceCode>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.device_codes;
    let query = statement(
        backend,
        &format!(
            "SELECT device_code_hash, user_code_hash, client_id, scope, status, subject, sid, \
             auth_time, acr, amr_json, tenant, interval_secs, last_polled_at, expires_at, consumed_at \
             FROM {table} WHERE user_code_hash = ? AND deleted_at IS NULL"
        ),
        vec![Value::from(user_code_hash.to_owned())],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(None);
    };
    Ok(Some(decode_device(&row)?))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn approve_device_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    user_code_hash: &str,
    subject: &str,
    sid: Option<&str>,
    auth_time: i64,
    acr: Option<&str>,
    amr: Vec<String>,
    tenant: Option<&str>,
    now: i64,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.device_codes;
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {table} SET status = 'approved', subject = ?, sid = ?, auth_time = ?, \
             acr = ?, amr_json = ?, tenant = ?, updated_at = ? \
             WHERE user_code_hash = ? AND status = 'pending' AND expires_at > ? AND deleted_at IS NULL"
        ),
        vec![
            Value::from(subject.to_owned()),
            Value::from(sid.map(str::to_owned)),
            ts_val(auth_time),
            Value::from(acr.map(str::to_owned)),
            Value::from(to_json(&amr)?),
            Value::from(tenant.map(str::to_owned)),
            ts_val(now),
            Value::from(user_code_hash.to_owned()),
            ts_val(now),
        ],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected() == 1)
}

pub(super) async fn deny_device_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    user_code_hash: &str,
    now: i64,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.device_codes;
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {table} SET status = 'denied', updated_at = ? \
             WHERE user_code_hash = ? AND status = 'pending' AND expires_at > ? AND deleted_at IS NULL"
        ),
        vec![
            ts_val(now),
            Value::from(user_code_hash.to_owned()),
            ts_val(now),
        ],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected() == 1)
}

pub(super) async fn poll_device_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    device_code_hash: &str,
    client_id: &str,
    now: i64,
) -> Result<DevicePollResult, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.device_codes;
    let query = statement(
        backend,
        &format!(
            "SELECT device_code_hash, user_code_hash, client_id, scope, status, subject, sid, \
             auth_time, acr, amr_json, tenant, interval_secs, last_polled_at, expires_at, consumed_at \
             FROM {table} WHERE device_code_hash = ? AND client_id = ? AND deleted_at IS NULL"
        ),
        vec![
            Value::from(device_code_hash.to_owned()),
            Value::from(client_id.to_owned()),
        ],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(DevicePollResult::NotFound);
    };
    let mut device = decode_device(&row)?;
    if device.expires_at <= now || device.status == DeviceCodeStatus::Consumed {
        return Ok(DevicePollResult::Expired);
    }
    if device.status == DeviceCodeStatus::Denied {
        return Ok(DevicePollResult::Denied);
    }
    if device.status == DeviceCodeStatus::Pending {
        if let Some(last) = device.last_polled_at {
            if now.saturating_sub(last) < device.interval_secs as i64 {
                let next_interval =
                    (device.interval_secs as i64).saturating_add(SLOW_DOWN_INCREMENT_SECS);
                let slow = statement(
                    backend,
                    &format!(
                        "UPDATE {table} SET interval_secs = ?, last_polled_at = ?, updated_at = ? \
                         WHERE device_code_hash = ? AND status = 'pending'"
                    ),
                    vec![
                        Value::from(next_interval),
                        ts_val(now),
                        ts_val(now),
                        Value::from(device_code_hash.to_owned()),
                    ],
                );
                let _ = db.execute_raw(slow).await.map_err(unavailable)?;
                return Ok(DevicePollResult::SlowDown {
                    next_interval_secs: next_interval as u64,
                });
            }
        }
        let touch = statement(
            backend,
            &format!(
                "UPDATE {table} SET last_polled_at = ?, updated_at = ? WHERE device_code_hash = ?"
            ),
            vec![
                ts_val(now),
                ts_val(now),
                Value::from(device_code_hash.to_owned()),
            ],
        );
        let _ = db.execute_raw(touch).await.map_err(unavailable)?;
        return Ok(DevicePollResult::Pending);
    }
    let consume = statement(
        backend,
        &format!(
            "UPDATE {table} SET status = 'consumed', consumed_at = ?, last_polled_at = ?, updated_at = ? \
             WHERE device_code_hash = ? AND client_id = ? AND status = 'approved' \
             AND consumed_at IS NULL AND expires_at > ?"
        ),
        vec![
            ts_val(now),
            ts_val(now),
            ts_val(now),
            Value::from(device_code_hash.to_owned()),
            Value::from(client_id.to_owned()),
            ts_val(now),
        ],
    );
    let updated = db.execute_raw(consume).await.map_err(unavailable)?;
    if updated.rows_affected() == 1 {
        device.status = DeviceCodeStatus::Consumed;
        device.consumed_at = Some(now);
        Ok(DevicePollResult::Approved(Box::new(device)))
    } else {
        Ok(DevicePollResult::Expired)
    }
}

fn decode_device(row: &QueryResult) -> Result<StoredDeviceCode, OAuthProviderError> {
    let status_raw: String = row.try_get("", "status").map_err(unavailable)?;
    let status = DeviceCodeStatus::parse(&status_raw)
        .ok_or_else(|| OAuthProviderError::storage_unavailable("unknown device status"))?;
    Ok(StoredDeviceCode {
        device_code_hash: row.try_get("", "device_code_hash").map_err(unavailable)?,
        user_code_hash: row.try_get("", "user_code_hash").map_err(unavailable)?,
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        scope: row.try_get("", "scope").map_err(unavailable)?,
        status,
        subject: row.try_get("", "subject").map_err(unavailable)?,
        sid: row.try_get("", "sid").map_err(unavailable)?,
        auth_time: row_opt_ts(row, "auth_time")?,
        acr: row.try_get("", "acr").map_err(unavailable)?,
        amr: from_json(&row.try_get::<String>("", "amr_json").map_err(unavailable)?)?,
        tenant: row.try_get("", "tenant").map_err(unavailable)?,
        interval_secs: row
            .try_get::<i64>("", "interval_secs")
            .map_err(unavailable)? as u64,
        last_polled_at: row_opt_ts(row, "last_polled_at")?,
        expires_at: row_ts(row, "expires_at")?,
        consumed_at: row_opt_ts(row, "consumed_at")?,
    })
}
