use super::clients::{from_json, to_json};
use super::{next_snowflake_id, opt_ts_val, row_opt_ts, row_ts, ts_val, unavailable};
use crate::auth::provider::{
    AuthCodeConsumeResult, OAuthProviderError, OAuthProviderTables, RefreshConsumeResult,
    StoredAuthCode, StoredToken, StoredTokenKind,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, Value};
use std::collections::BTreeSet;

pub(super) async fn save_auth_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    code: StoredAuthCode,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.auth_codes;
    let stmt = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, code_hash, grant_id, client_id, subject, sid, redirect_uri, \
             scope, code_challenge, code_challenge_method, nonce, auth_time, acr, amr_json, \
             tenant, expires_at, consumed_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(code.code_hash),
            Value::from(code.grant_id),
            Value::from(code.client_id),
            Value::from(code.subject),
            Value::from(code.sid),
            Value::from(code.redirect_uri),
            Value::from(code.scope),
            Value::from(code.code_challenge),
            Value::from(code.code_challenge_method),
            Value::from(code.nonce),
            ts_val(code.auth_time),
            Value::from(code.acr),
            Value::from(to_json(&code.amr)?),
            Value::from(code.tenant),
            ts_val(code.expires_at),
            opt_ts_val(code.consumed_at),
        ],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

/// 原子条件更新单次消费授权码；并发竞争下仅 1 个请求 `rows_affected == 1`，二次消费触发同 `grant_id` 整链吊销。
pub(super) async fn consume_auth_code(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    code_hash: &str,
    now: i64,
) -> Result<AuthCodeConsumeResult, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.auth_codes;
    let consume = statement(
        backend,
        &format!(
            "UPDATE {table} SET consumed_at = ?, updated_at = ? \
             WHERE code_hash = ? AND consumed_at IS NULL AND expires_at > ? AND deleted_at IS NULL"
        ),
        vec![
            ts_val(now),
            ts_val(now),
            Value::from(code_hash.to_owned()),
            ts_val(now),
        ],
    );
    let updated = db.execute_raw(consume).await.map_err(unavailable)?;
    let query = statement(
        backend,
        &format!(
            "SELECT code_hash, grant_id, client_id, subject, sid, redirect_uri, scope, \
             code_challenge, code_challenge_method, nonce, auth_time, acr, amr_json, tenant, \
             expires_at, consumed_at FROM {table} WHERE code_hash = ?"
        ),
        vec![Value::from(code_hash.to_owned())],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(AuthCodeConsumeResult::NotFound);
    };
    let record = decode_auth_code(&row)?;
    if updated.rows_affected() == 1 {
        return Ok(AuthCodeConsumeResult::Consumed(Box::new(record)));
    }
    if record.consumed_at.is_some() {
        let _ = revoke_grant(db, tables, &record.grant_id, now).await?;
        return Ok(AuthCodeConsumeResult::Replayed {
            grant_id: record.grant_id,
            client_id: record.client_id,
            subject: record.subject,
        });
    }
    Ok(AuthCodeConsumeResult::Expired)
}

pub(super) async fn save_token(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    token: StoredToken,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.tokens;
    let stmt = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, token_hash, token_kind, grant_id, family_id, \
             parent_token_hash, client_id, subject, sid, scope, audience_json, auth_time, acr, \
             amr_json, tenant, issued_at, expires_at, consumed_at, revoked_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(token.token_hash),
            Value::from(token.token_kind.as_str().to_owned()),
            Value::from(token.grant_id),
            Value::from(token.family_id),
            Value::from(token.parent_token_hash),
            Value::from(token.client_id),
            Value::from(token.subject),
            Value::from(token.sid),
            Value::from(token.scope),
            Value::from(to_json(&token.audience)?),
            opt_ts_val(token.auth_time),
            Value::from(token.acr),
            Value::from(to_json(&token.amr)?),
            Value::from(token.tenant),
            ts_val(token.issued_at),
            ts_val(token.expires_at),
            opt_ts_val(token.consumed_at),
            opt_ts_val(token.revoked_at),
        ],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn find_token(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    token_hash: &str,
) -> Result<Option<StoredToken>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.tokens;
    let query = statement(
        backend,
        &format!(
            "SELECT token_hash, token_kind, grant_id, family_id, parent_token_hash, client_id, \
             subject, sid, scope, audience_json, auth_time, acr, amr_json, tenant, issued_at, \
             expires_at, consumed_at, revoked_at FROM {table} WHERE token_hash = ? AND deleted_at IS NULL"
        ),
        vec![Value::from(token_hash.to_owned())],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(None);
    };
    Ok(Some(decode_token(&row)?))
}

/// 原子轮换 Refresh Token：旧令牌被再次提交时立即吊销整个 `family_id` 刷新链。
pub(super) async fn consume_refresh_token(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    token_hash: &str,
    now: i64,
) -> Result<RefreshConsumeResult, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.tokens;
    let consume = statement(
        backend,
        &format!(
            "UPDATE {table} SET consumed_at = ?, updated_at = ? \
             WHERE token_hash = ? AND token_kind = 'refresh' AND consumed_at IS NULL \
             AND revoked_at IS NULL AND expires_at > ? AND deleted_at IS NULL"
        ),
        vec![
            ts_val(now),
            ts_val(now),
            Value::from(token_hash.to_owned()),
            ts_val(now),
        ],
    );
    let updated = db.execute_raw(consume).await.map_err(unavailable)?;
    let Some(record) = find_token(db, tables, token_hash).await? else {
        return Ok(RefreshConsumeResult::NotFound);
    };
    if record.token_kind != StoredTokenKind::Refresh {
        return Ok(RefreshConsumeResult::NotFound);
    }
    if updated.rows_affected() == 1 {
        return Ok(RefreshConsumeResult::Consumed(Box::new(record)));
    }
    if record.consumed_at.is_some() {
        let _ = revoke_family(db, tables, &record.family_id, now).await?;
        return Ok(RefreshConsumeResult::Replayed {
            family_id: record.family_id,
            client_id: record.client_id,
            subject: record.subject,
        });
    }
    if record.revoked_at.is_some() {
        return Ok(RefreshConsumeResult::Revoked);
    }
    Ok(RefreshConsumeResult::Expired)
}

pub(super) async fn revoke_token(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    token_hash: &str,
    now: i64,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? WHERE token_hash = ? AND revoked_at IS NULL",
            tables.tokens
        ),
        vec![ts_val(now), ts_val(now), Value::from(token_hash.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected() > 0)
}

pub(super) async fn revoke_grant(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    grant_id: &str,
    now: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? WHERE grant_id = ? AND revoked_at IS NULL",
            tables.tokens
        ),
        vec![ts_val(now), ts_val(now), Value::from(grant_id.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected())
}

pub(super) async fn revoke_family(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    family_id: &str,
    now: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? WHERE family_id = ? AND revoked_at IS NULL",
            tables.tokens
        ),
        vec![ts_val(now), ts_val(now), Value::from(family_id.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected())
}

pub(super) async fn active_clients_for_subject(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    subject: &str,
    sid: Option<&str>,
) -> Result<Vec<String>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let mut set = BTreeSet::new();
    for table in [&tables.tokens, &tables.auth_codes] {
        let (sql, vals) = match sid {
            Some(sid) => (
                format!("SELECT DISTINCT client_id FROM {table} WHERE subject = ? AND sid = ?"),
                vec![Value::from(subject.to_owned()), Value::from(sid.to_owned())],
            ),
            None => (
                format!("SELECT DISTINCT client_id FROM {table} WHERE subject = ?"),
                vec![Value::from(subject.to_owned())],
            ),
        };
        let rows = db
            .query_all_raw(statement(backend, &sql, vals))
            .await
            .map_err(unavailable)?;
        for row in rows {
            let cid: String = row.try_get("", "client_id").map_err(unavailable)?;
            set.insert(cid);
        }
    }
    Ok(set.into_iter().collect())
}

fn decode_auth_code(row: &QueryResult) -> Result<StoredAuthCode, OAuthProviderError> {
    Ok(StoredAuthCode {
        code_hash: row.try_get("", "code_hash").map_err(unavailable)?,
        grant_id: row.try_get("", "grant_id").map_err(unavailable)?,
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        subject: row.try_get("", "subject").map_err(unavailable)?,
        sid: row.try_get("", "sid").map_err(unavailable)?,
        redirect_uri: row.try_get("", "redirect_uri").map_err(unavailable)?,
        scope: row.try_get("", "scope").map_err(unavailable)?,
        code_challenge: row.try_get("", "code_challenge").map_err(unavailable)?,
        code_challenge_method: row
            .try_get("", "code_challenge_method")
            .map_err(unavailable)?,
        nonce: row.try_get("", "nonce").map_err(unavailable)?,
        auth_time: row_ts(row, "auth_time")?,
        acr: row.try_get("", "acr").map_err(unavailable)?,
        amr: from_json(&row.try_get::<String>("", "amr_json").map_err(unavailable)?)?,
        tenant: row.try_get("", "tenant").map_err(unavailable)?,
        expires_at: row_ts(row, "expires_at")?,
        consumed_at: row_opt_ts(row, "consumed_at")?,
    })
}

pub(super) fn decode_token(row: &QueryResult) -> Result<StoredToken, OAuthProviderError> {
    let raw_kind: String = row.try_get("", "token_kind").map_err(unavailable)?;
    let token_kind = StoredTokenKind::parse(&raw_kind)
        .ok_or_else(|| OAuthProviderError::storage_unavailable("unknown token_kind in database"))?;
    Ok(StoredToken {
        token_hash: row.try_get("", "token_hash").map_err(unavailable)?,
        token_kind,
        grant_id: row.try_get("", "grant_id").map_err(unavailable)?,
        family_id: row.try_get("", "family_id").map_err(unavailable)?,
        parent_token_hash: row.try_get("", "parent_token_hash").map_err(unavailable)?,
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        subject: row.try_get("", "subject").map_err(unavailable)?,
        sid: row.try_get("", "sid").map_err(unavailable)?,
        scope: row.try_get("", "scope").map_err(unavailable)?,
        audience: from_json(
            &row.try_get::<String>("", "audience_json")
                .map_err(unavailable)?,
        )?,
        auth_time: row_opt_ts(row, "auth_time")?,
        acr: row.try_get("", "acr").map_err(unavailable)?,
        amr: from_json(&row.try_get::<String>("", "amr_json").map_err(unavailable)?)?,
        tenant: row.try_get("", "tenant").map_err(unavailable)?,
        issued_at: row_ts(row, "issued_at")?,
        expires_at: row_ts(row, "expires_at")?,
        consumed_at: row_opt_ts(row, "consumed_at")?,
        revoked_at: row_opt_ts(row, "revoked_at")?,
    })
}
