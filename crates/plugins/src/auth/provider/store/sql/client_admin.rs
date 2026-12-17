use super::clients::{decode_client, find_client, from_json, to_json, CLIENT_SELECT_COLS};
use super::tokens::decode_token;
use super::{row_opt_ts, row_ts, ts_val, unavailable};
use crate::auth::provider::{
    OAuthProviderError, OAuthProviderTables, StoredClient, StoredConsent, StoredToken,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};
use std::collections::BTreeSet;

pub(super) async fn list_clients(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
) -> Result<Vec<StoredClient>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.clients;
    let query = statement(
        backend,
        &format!(
            "SELECT {CLIENT_SELECT_COLS} FROM {table} WHERE deleted_at IS NULL \
             ORDER BY created_at DESC, client_id ASC"
        ),
        vec![],
    );
    let rows = db.query_all_raw(query).await.map_err(unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(decode_client(&row)?);
    }
    Ok(out)
}

pub(super) async fn delete_client(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!("DELETE FROM {} WHERE client_id = ?", tables.clients),
        vec![Value::from(client_id.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    if res.rows_affected() > 0 {
        for table in [&tables.tokens, &tables.consents, &tables.auth_codes] {
            let clean = statement(
                backend,
                &format!("DELETE FROM {table} WHERE client_id = ?"),
                vec![Value::from(client_id.to_owned())],
            );
            let _ = db.execute_raw(clean).await;
        }
        return Ok(true);
    }
    Ok(false)
}

pub(super) async fn touch_client_used(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    secret_id: Option<&str>,
    now: i64,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.clients;
    if let Some(target_secret_id) = secret_id {
        if let Some(mut client) = find_client(db, tables, client_id).await? {
            if !client.secrets.is_empty() {
                for secret in &mut client.secrets {
                    if secret.id == target_secret_id {
                        secret.last_used_at = Some(now);
                    }
                }
                let secrets_json = to_json(&client.secrets)?;
                let stmt = statement(
                    backend,
                    &format!(
                        "UPDATE {table} SET last_used_at = ?, secrets_json = ?, updated_at = ? \
                         WHERE client_id = ? AND deleted_at IS NULL"
                    ),
                    vec![
                        ts_val(now),
                        Value::from(secrets_json),
                        ts_val(now),
                        Value::from(client_id.to_owned()),
                    ],
                );
                db.execute_raw(stmt).await.map_err(unavailable)?;
                return Ok(());
            }
        }
    }
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {table} SET last_used_at = ?, updated_at = ? \
             WHERE client_id = ? AND deleted_at IS NULL"
        ),
        vec![ts_val(now), ts_val(now), Value::from(client_id.to_owned())],
    );
    db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn revoke_client_tokens(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    now: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? \
             WHERE client_id = ? AND revoked_at IS NULL AND deleted_at IS NULL",
            tables.tokens
        ),
        vec![ts_val(now), ts_val(now), Value::from(client_id.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected())
}

pub(super) async fn revoke_client_subject_tokens(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    subject: &str,
    now: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? \
             WHERE client_id = ? AND subject = ? AND revoked_at IS NULL AND deleted_at IS NULL",
            tables.tokens
        ),
        vec![
            ts_val(now),
            ts_val(now),
            Value::from(client_id.to_owned()),
            Value::from(subject.to_owned()),
        ],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected())
}

pub(super) async fn list_client_tokens(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    now: i64,
) -> Result<Vec<StoredToken>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.tokens;
    let query = statement(
        backend,
        &format!(
            "SELECT token_hash, token_kind, grant_id, family_id, parent_token_hash, client_id, \
             subject, sid, scope, audience_json, auth_time, acr, amr_json, tenant, issued_at, \
             expires_at, consumed_at, revoked_at FROM {table} \
             WHERE client_id = ? AND revoked_at IS NULL AND consumed_at IS NULL \
             AND expires_at > ? AND deleted_at IS NULL ORDER BY issued_at DESC"
        ),
        vec![Value::from(client_id.to_owned()), ts_val(now)],
    );
    let rows = db.query_all_raw(query).await.map_err(unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(decode_token(&row)?);
    }
    Ok(out)
}

pub(super) async fn list_client_consents(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
) -> Result<Vec<StoredConsent>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.consents;
    let query = statement(
        backend,
        &format!(
            "SELECT subject, client_id, granted_scopes, updated_at, revoked_at FROM {table} \
             WHERE client_id = ? AND revoked_at IS NULL AND deleted_at IS NULL \
             ORDER BY updated_at DESC"
        ),
        vec![Value::from(client_id.to_owned())],
    );
    let rows = db.query_all_raw(query).await.map_err(unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let raw_scopes: String = row.try_get("", "granted_scopes").map_err(unavailable)?;
        out.push(StoredConsent {
            subject: row.try_get("", "subject").map_err(unavailable)?,
            client_id: row.try_get("", "client_id").map_err(unavailable)?,
            granted_scopes: from_json(&raw_scopes)?,
            updated_at: row_ts(&row, "updated_at")?,
            revoked_at: row_opt_ts(&row, "revoked_at")?,
        });
    }
    Ok(out)
}

pub(super) async fn revoke_consent(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    subject: &str,
    client_id: &str,
    now: i64,
) -> Result<bool, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? \
             WHERE subject = ? AND client_id = ? AND revoked_at IS NULL AND deleted_at IS NULL",
            tables.consents
        ),
        vec![
            ts_val(now),
            ts_val(now),
            Value::from(subject.to_owned()),
            Value::from(client_id.to_owned()),
        ],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected() > 0)
}

pub(super) async fn revoke_client_consents(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    now: i64,
) -> Result<u64, OAuthProviderError> {
    let backend = db.get_database_backend();
    let stmt = statement(
        backend,
        &format!(
            "UPDATE {} SET revoked_at = ?, updated_at = ? \
             WHERE client_id = ? AND revoked_at IS NULL AND deleted_at IS NULL",
            tables.consents
        ),
        vec![ts_val(now), ts_val(now), Value::from(client_id.to_owned())],
    );
    let res = db.execute_raw(stmt).await.map_err(unavailable)?;
    Ok(res.rows_affected())
}

pub(super) async fn list_client_active_subjects(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
    now: i64,
) -> Result<Vec<String>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let mut subjects = BTreeSet::new();
    let tok_q = statement(
        backend,
        &format!(
            "SELECT DISTINCT subject FROM {} WHERE client_id = ? AND subject IS NOT NULL \
             AND revoked_at IS NULL AND consumed_at IS NULL AND expires_at > ? AND deleted_at IS NULL",
            tables.tokens
        ),
        vec![Value::from(client_id.to_owned()), ts_val(now)],
    );
    for row in db.query_all_raw(tok_q).await.map_err(unavailable)? {
        if let Ok(Some(sub)) = row.try_get::<Option<String>>("", "subject") {
            subjects.insert(sub);
        }
    }
    let con_q = statement(
        backend,
        &format!(
            "SELECT DISTINCT subject FROM {} WHERE client_id = ? \
             AND revoked_at IS NULL AND deleted_at IS NULL",
            tables.consents
        ),
        vec![Value::from(client_id.to_owned())],
    );
    for row in db.query_all_raw(con_q).await.map_err(unavailable)? {
        if let Ok(sub) = row.try_get::<String>("", "subject") {
            subjects.insert(sub);
        }
    }
    Ok(subjects.into_iter().collect())
}
