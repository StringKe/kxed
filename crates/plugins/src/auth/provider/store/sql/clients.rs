use super::{next_snowflake_id, opt_ts_val, row_opt_ts, row_ts, ts_val, unavailable};
use crate::auth::provider::{
    AccessTokenFormat, OAuthClientType, OAuthProviderError, OAuthProviderTables, StoredClient,
    StoredConsent,
};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};

pub(super) const CLIENT_SELECT_COLS: &str = "client_id, client_name, client_secret_hash, \
    is_confidential, is_active, skip_consent, access_token_format, redirect_uris_json, \
    post_logout_redirect_uris_json, grant_types_json, response_types_json, allowed_scopes_json, \
    audiences_json, backchannel_logout_uri, is_dynamic, client_type, description, logo_uri, \
    client_uri, policy_uri, allowed_claims_json, allowed_app_roles_json, secrets_json, \
    last_used_at, created_at";

pub(super) async fn upsert_client(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client: StoredClient,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.clients;
    let redirect_json = to_json(&client.redirect_uris)?;
    let post_logout_json = to_json(&client.post_logout_redirect_uris)?;
    let grant_json = to_json(&client.grant_types)?;
    let response_json = to_json(&client.response_types)?;
    let scopes_json = to_json(&client.allowed_scopes)?;
    let audiences_json = to_json(&client.audiences)?;
    let claims_json = to_json(&client.allowed_claims)?;
    let roles_json = to_json(&client.allowed_app_roles)?;
    let secrets_json = to_json(&client.secrets)?;
    let format_str = client.access_token_format.map(|fmt| match fmt {
        AccessTokenFormat::Jwt => "jwt".to_owned(),
        AccessTokenFormat::Opaque => "opaque".to_owned(),
    });
    let client_type_str = client.client_type.as_str().to_owned();
    let now_ts = crate::auth::provider::crypto::now_unix_secs().unwrap_or(client.created_at);
    let update = statement(
        backend,
        &format!(
            "UPDATE {table} SET client_name = ?, client_secret_hash = ?, is_confidential = ?, \
             is_active = ?, skip_consent = ?, access_token_format = ?, redirect_uris_json = ?, \
             post_logout_redirect_uris_json = ?, grant_types_json = ?, response_types_json = ?, \
             allowed_scopes_json = ?, audiences_json = ?, backchannel_logout_uri = ?, \
             is_dynamic = ?, client_type = ?, description = ?, logo_uri = ?, client_uri = ?, \
             policy_uri = ?, allowed_claims_json = ?, allowed_app_roles_json = ?, \
             secrets_json = ?, last_used_at = ?, deleted_at = NULL, updated_at = ? \
             WHERE client_id = ?"
        ),
        vec![
            Value::from(client.client_name.clone()),
            Value::from(client.client_secret_hash.clone()),
            Value::from(i16::from(client.is_confidential)),
            Value::from(i16::from(client.is_active)),
            Value::from(i16::from(client.skip_consent)),
            Value::from(format_str.clone()),
            Value::from(redirect_json.clone()),
            Value::from(post_logout_json.clone()),
            Value::from(grant_json.clone()),
            Value::from(response_json.clone()),
            Value::from(scopes_json.clone()),
            Value::from(audiences_json.clone()),
            Value::from(client.backchannel_logout_uri.clone()),
            Value::from(i16::from(client.is_dynamic)),
            Value::from(client_type_str.clone()),
            Value::from(client.description.clone()),
            Value::from(client.logo_uri.clone()),
            Value::from(client.client_uri.clone()),
            Value::from(client.policy_uri.clone()),
            Value::from(claims_json.clone()),
            Value::from(roles_json.clone()),
            Value::from(secrets_json.clone()),
            opt_ts_val(client.last_used_at),
            ts_val(now_ts),
            Value::from(client.client_id.clone()),
        ],
    );
    let updated = db.execute_raw(update).await.map_err(unavailable)?;
    if updated.rows_affected() > 0 {
        return Ok(());
    }
    let insert = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, client_id, client_name, client_secret_hash, is_confidential, \
             is_active, skip_consent, access_token_format, redirect_uris_json, \
             post_logout_redirect_uris_json, grant_types_json, response_types_json, \
             allowed_scopes_json, audiences_json, backchannel_logout_uri, is_dynamic, \
             client_type, description, logo_uri, client_uri, policy_uri, allowed_claims_json, \
             allowed_app_roles_json, secrets_json, last_used_at, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(client.client_id),
            Value::from(client.client_name),
            Value::from(client.client_secret_hash),
            Value::from(i16::from(client.is_confidential)),
            Value::from(i16::from(client.is_active)),
            Value::from(i16::from(client.skip_consent)),
            Value::from(format_str),
            Value::from(redirect_json),
            Value::from(post_logout_json),
            Value::from(grant_json),
            Value::from(response_json),
            Value::from(scopes_json),
            Value::from(audiences_json),
            Value::from(client.backchannel_logout_uri),
            Value::from(i16::from(client.is_dynamic)),
            Value::from(client_type_str),
            Value::from(client.description),
            Value::from(client.logo_uri),
            Value::from(client.client_uri),
            Value::from(client.policy_uri),
            Value::from(claims_json),
            Value::from(roles_json),
            Value::from(secrets_json),
            opt_ts_val(client.last_used_at),
            ts_val(client.created_at),
            ts_val(now_ts),
        ],
    );
    db.execute_raw(insert).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn find_client(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    client_id: &str,
) -> Result<Option<StoredClient>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.clients;
    let query = statement(
        backend,
        &format!(
            "SELECT {CLIENT_SELECT_COLS} FROM {table} WHERE client_id = ? AND deleted_at IS NULL"
        ),
        vec![Value::from(client_id.to_owned())],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(None);
    };
    Ok(Some(decode_client(&row)?))
}

pub(super) async fn list_backchannel_logout_clients(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
) -> Result<Vec<StoredClient>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.clients;
    let query = statement(
        backend,
        &format!(
            "SELECT {CLIENT_SELECT_COLS} FROM {table} WHERE is_active <> 0 \
             AND backchannel_logout_uri IS NOT NULL AND backchannel_logout_uri <> '' \
             AND deleted_at IS NULL"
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

pub(super) fn decode_client(
    row: &sea_orm::QueryResult,
) -> Result<StoredClient, OAuthProviderError> {
    let fmt: Option<String> = row
        .try_get("", "access_token_format")
        .map_err(unavailable)?;
    let access_token_format = match fmt.as_deref() {
        Some("jwt") => Some(AccessTokenFormat::Jwt),
        Some("opaque") => Some(AccessTokenFormat::Opaque),
        _ => None,
    };
    let is_confidential = row
        .try_get::<i16>("", "is_confidential")
        .map_err(unavailable)?
        != 0;
    let raw_type: Option<String> = row.try_get("", "client_type").ok().flatten();
    let client_type = raw_type
        .as_deref()
        .and_then(OAuthClientType::parse)
        .unwrap_or(if is_confidential {
            OAuthClientType::Confidential
        } else {
            OAuthClientType::Public
        });
    let raw_claims: Option<String> = row.try_get("", "allowed_claims_json").ok().flatten();
    let raw_roles: Option<String> = row.try_get("", "allowed_app_roles_json").ok().flatten();
    let raw_secrets: Option<String> = row.try_get("", "secrets_json").ok().flatten();
    Ok(StoredClient {
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        client_name: row.try_get("", "client_name").map_err(unavailable)?,
        client_secret_hash: row.try_get("", "client_secret_hash").map_err(unavailable)?,
        is_confidential,
        is_active: row.try_get::<i16>("", "is_active").map_err(unavailable)? != 0,
        skip_consent: row
            .try_get::<i16>("", "skip_consent")
            .map_err(unavailable)?
            != 0,
        access_token_format,
        redirect_uris: from_json(
            &row.try_get::<String>("", "redirect_uris_json")
                .map_err(unavailable)?,
        )?,
        post_logout_redirect_uris: from_json(
            &row.try_get::<String>("", "post_logout_redirect_uris_json")
                .map_err(unavailable)?,
        )?,
        grant_types: from_json(
            &row.try_get::<String>("", "grant_types_json")
                .map_err(unavailable)?,
        )?,
        response_types: from_json(
            &row.try_get::<String>("", "response_types_json")
                .map_err(unavailable)?,
        )?,
        allowed_scopes: from_json(
            &row.try_get::<String>("", "allowed_scopes_json")
                .map_err(unavailable)?,
        )?,
        audiences: from_json(
            &row.try_get::<String>("", "audiences_json")
                .map_err(unavailable)?,
        )?,
        backchannel_logout_uri: row
            .try_get("", "backchannel_logout_uri")
            .map_err(unavailable)?,
        is_dynamic: row.try_get::<i16>("", "is_dynamic").map_err(unavailable)? != 0,
        created_at: row_ts(row, "created_at")?,
        client_type,
        description: row.try_get("", "description").ok().flatten(),
        logo_uri: row.try_get("", "logo_uri").ok().flatten(),
        client_uri: row.try_get("", "client_uri").ok().flatten(),
        policy_uri: row.try_get("", "policy_uri").ok().flatten(),
        allowed_claims: opt_from_json(raw_claims.as_deref())?,
        allowed_app_roles: opt_from_json(raw_roles.as_deref())?,
        secrets: opt_from_json(raw_secrets.as_deref())?,
        last_used_at: row_opt_ts(row, "last_used_at").unwrap_or(None),
    })
}

pub(super) async fn save_consent(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    consent: StoredConsent,
) -> Result<(), OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.consents;
    let scopes_json = to_json(&consent.granted_scopes)?;
    let update = statement(
        backend,
        &format!(
            "UPDATE {table} SET granted_scopes = ?, revoked_at = ?, updated_at = ? \
             WHERE subject = ? AND client_id = ?"
        ),
        vec![
            Value::from(scopes_json.clone()),
            opt_ts_val(consent.revoked_at),
            ts_val(consent.updated_at),
            Value::from(consent.subject.clone()),
            Value::from(consent.client_id.clone()),
        ],
    );
    let updated = db.execute_raw(update).await.map_err(unavailable)?;
    if updated.rows_affected() > 0 {
        return Ok(());
    }
    let insert = statement(
        backend,
        &format!(
            "INSERT INTO {table} (id, subject, client_id, granted_scopes, revoked_at, \
             created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)"
        ),
        vec![
            Value::from(next_snowflake_id()),
            Value::from(consent.subject),
            Value::from(consent.client_id),
            Value::from(scopes_json),
            opt_ts_val(consent.revoked_at),
            ts_val(consent.updated_at),
            ts_val(consent.updated_at),
        ],
    );
    db.execute_raw(insert).await.map_err(unavailable)?;
    Ok(())
}

pub(super) async fn find_consent(
    db: &DatabaseConnection,
    tables: &OAuthProviderTables,
    subject: &str,
    client_id: &str,
) -> Result<Option<StoredConsent>, OAuthProviderError> {
    let backend = db.get_database_backend();
    let table = &tables.consents;
    let query = statement(
        backend,
        &format!(
            "SELECT subject, client_id, granted_scopes, updated_at, revoked_at \
             FROM {table} WHERE subject = ? AND client_id = ? AND revoked_at IS NULL AND deleted_at IS NULL"
        ),
        vec![
            Value::from(subject.to_owned()),
            Value::from(client_id.to_owned()),
        ],
    );
    let Some(row) = db.query_one_raw(query).await.map_err(unavailable)? else {
        return Ok(None);
    };
    let raw_scopes: String = row.try_get("", "granted_scopes").map_err(unavailable)?;
    Ok(Some(StoredConsent {
        subject: row.try_get("", "subject").map_err(unavailable)?,
        client_id: row.try_get("", "client_id").map_err(unavailable)?,
        granted_scopes: from_json(&raw_scopes)?,
        updated_at: row_ts(&row, "updated_at")?,
        revoked_at: row_opt_ts(&row, "revoked_at")?,
    }))
}

pub(super) fn to_json<T: serde::Serialize>(value: &T) -> Result<String, OAuthProviderError> {
    serde_json::to_string(value).map_err(|err| OAuthProviderError::internal(err.to_string()))
}

pub(super) fn from_json<T: serde::de::DeserializeOwned>(
    raw: &str,
) -> Result<T, OAuthProviderError> {
    serde_json::from_str(raw)
        .map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))
}

fn opt_from_json<T: serde::de::DeserializeOwned + Default>(
    raw: Option<&str>,
) -> Result<T, OAuthProviderError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(text) => from_json(text),
        None => Ok(T::default()),
    }
}
