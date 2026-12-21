//! 跨方言值编解码与核心表（`users` / `user_identities` / `user_credentials`）行解码器。

use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, User, UserCredential,
    UserIdentity, UserKind, UserStatus,
};
use sea_orm::{DbBackend, DbErr, QueryResult, Value};
use time::{OffsetDateTime, PrimitiveDateTime};

/// 将 [`UtcTimestamp`] 编码为匹配目标方言列的绑定值。
pub(super) fn ts_val(backend: DbBackend, ts: UtcTimestamp) -> Value {
    match backend {
        DbBackend::Sqlite => Value::String(Some(ts.to_fixed_rfc3339())),
        DbBackend::Postgres => Value::TimeDateTimeWithTimeZone(Some(to_offset_utc(ts))),
        DbBackend::MySql | _ => Value::TimeDateTime(Some(to_primitive_utc(ts))),
    }
}

/// 将可选 [`UtcTimestamp`] 编码为匹配目标方言列的可空绑定值。
pub(super) fn opt_ts_val(backend: DbBackend, ts: Option<UtcTimestamp>) -> Value {
    match backend {
        DbBackend::Sqlite => Value::String(ts.map(UtcTimestamp::to_fixed_rfc3339)),
        DbBackend::Postgres => Value::TimeDateTimeWithTimeZone(ts.map(to_offset_utc)),
        DbBackend::MySql | _ => Value::TimeDateTime(ts.map(to_primitive_utc)),
    }
}

/// 将布尔值编码为匹配目标方言列的绑定值。
pub(super) fn bool_val(backend: DbBackend, flag: bool) -> Value {
    match backend {
        DbBackend::Postgres => Value::Bool(Some(flag)),
        DbBackend::MySql | DbBackend::Sqlite | _ => Value::TinyInt(Some(i8::from(flag))),
    }
}

/// 构造带 `!` 转义符的跨方言 `LIKE` 前缀匹配模式。
pub(super) fn like_prefix_pattern(prefix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + 4);
    for ch in prefix.trim().to_ascii_lowercase().chars() {
        if matches!(ch, '!' | '%' | '_') {
            out.push('!');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

pub(super) fn to_offset_utc(ts: UtcTimestamp) -> OffsetDateTime {
    let nanos = i128::from(ts.as_unix_micros()) * 1_000;
    OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

pub(super) fn to_primitive_utc(ts: UtcTimestamp) -> PrimitiveDateTime {
    let dt = to_offset_utc(ts);
    PrimitiveDateTime::new(dt.date(), dt.time())
}

pub(super) fn row_ts(row: &QueryResult, col: &str) -> Result<UtcTimestamp, IdentityError> {
    row_opt_ts(row, col)?.ok_or_else(|| corrupt(format!("missing timestamp column {col}")))
}

pub(super) fn row_opt_ts(
    row: &QueryResult,
    col: &str,
) -> Result<Option<UtcTimestamp>, IdentityError> {
    if let Ok(opt) = row.try_get::<Option<PrimitiveDateTime>>("", col) {
        return Ok(opt.map(|dt| {
            let utc = dt.assume_utc();
            let micros = (utc.unix_timestamp_nanos() / 1_000) as i64;
            UtcTimestamp::from_unix_micros(micros)
        }));
    }
    if let Ok(opt) = row.try_get::<Option<OffsetDateTime>>("", col) {
        return Ok(opt.map(|dt| {
            let micros = (dt.unix_timestamp_nanos() / 1_000) as i64;
            UtcTimestamp::from_unix_micros(micros)
        }));
    }
    let text: Option<String> = row.try_get("", col).map_err(decode_err)?;
    text.map(|raw| UtcTimestamp::parse(&raw).map_err(|err| corrupt(err.to_string())))
        .transpose()
}

pub(super) fn row_bool(row: &QueryResult, col: &str) -> Result<bool, IdentityError> {
    if let Ok(v) = row.try_get::<bool>("", col) {
        return Ok(v);
    }
    if let Ok(v) = row.try_get::<i8>("", col) {
        return Ok(v != 0);
    }
    if let Ok(v) = row.try_get::<i16>("", col) {
        return Ok(v != 0);
    }
    if let Ok(v) = row.try_get::<i32>("", col) {
        return Ok(v != 0);
    }
    let v: i64 = row.try_get("", col).map_err(decode_err)?;
    Ok(v != 0)
}

pub(super) fn row_count(row: &QueryResult) -> Result<u64, IdentityError> {
    let val: i64 = row.try_get_by_index(0).map_err(decode_err)?;
    u64::try_from(val).map_err(|_| corrupt("negative count"))
}

pub(super) fn decode_err(err: DbErr) -> IdentityError {
    IdentityError::AuthenticationUnavailable(format!("row decode error: {err}"))
}

pub(super) fn corrupt(msg: impl Into<String>) -> IdentityError {
    IdentityError::AuthenticationUnavailable(msg.into())
}

pub(super) fn decode_user(row: &QueryResult) -> Result<User, IdentityError> {
    decode_user_prefixed(row, "")
}

pub(super) fn decode_user_prefixed(row: &QueryResult, p: &str) -> Result<User, IdentityError> {
    let col = |name: &str| format!("{p}{name}");
    let kind_raw: String = row.try_get("", &col("kind")).map_err(decode_err)?;
    let status_raw: String = row.try_get("", &col("status")).map_err(decode_err)?;
    Ok(User {
        id: row.try_get("", &col("id")).map_err(decode_err)?,
        realm_id: row.try_get("", &col("realm_id")).map_err(decode_err)?,
        public_id: row.try_get("", &col("public_id")).map_err(decode_err)?,
        kind: UserKind::parse(&kind_raw).ok_or_else(|| corrupt(format!("bad kind: {kind_raw}")))?,
        status: UserStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad status: {status_raw}")))?,
        status_reason: row.try_get("", &col("status_reason")).map_err(decode_err)?,
        merged_into_user_id: row
            .try_get("", &col("merged_into_user_id"))
            .map_err(decode_err)?,
        security_stamp: row
            .try_get("", &col("security_stamp"))
            .map_err(decode_err)?,
        revoked_before_at: row_opt_ts(row, &col("revoked_before_at"))?,
        preferred_locale: row
            .try_get("", &col("preferred_locale"))
            .map_err(decode_err)?,
        timezone: row.try_get("", &col("timezone")).map_err(decode_err)?,
        erased_at: row_opt_ts(row, &col("erased_at"))?,
        lock_version: row.try_get("", &col("lock_version")).map_err(decode_err)?,
        created_at: row_ts(row, &col("created_at"))?,
        created_by_id: row.try_get("", &col("created_by_id")).map_err(decode_err)?,
        created_by_type: row
            .try_get("", &col("created_by_type"))
            .map_err(decode_err)?,
        updated_at: row_ts(row, &col("updated_at"))?,
        updated_by_id: row.try_get("", &col("updated_by_id")).map_err(decode_err)?,
        updated_by_type: row
            .try_get("", &col("updated_by_type"))
            .map_err(decode_err)?,
        deleted_at: row_opt_ts(row, &col("deleted_at"))?,
        deleted_by_id: row.try_get("", &col("deleted_by_id")).map_err(decode_err)?,
        deleted_by_type: row
            .try_get("", &col("deleted_by_type"))
            .map_err(decode_err)?,
    })
}

pub(super) fn decode_identity(row: &QueryResult) -> Result<UserIdentity, IdentityError> {
    let type_raw: String = row.try_get("", "identity_type").map_err(decode_err)?;
    let status_raw: String = row.try_get("", "status").map_err(decode_err)?;
    Ok(UserIdentity {
        id: row.try_get("", "id").map_err(decode_err)?,
        user_id: row.try_get("", "user_id").map_err(decode_err)?,
        scope_key: row.try_get("", "scope_key").map_err(decode_err)?,
        identity_type: IdentityType::parse(&type_raw)
            .ok_or_else(|| corrupt(format!("bad identity_type: {type_raw}")))?,
        identifier_key: row.try_get("", "identifier_key").map_err(decode_err)?,
        identifier_raw: row.try_get("", "identifier_raw").map_err(decode_err)?,
        erased_hash: row.try_get("", "erased_hash").map_err(decode_err)?,
        erased_lock_hash: row.try_get("", "erased_lock_hash").map_err(decode_err)?,
        is_primary: row_bool(row, "is_primary")?,
        verified_at: row_opt_ts(row, "verified_at")?,
        verified_source: row.try_get("", "verified_source").map_err(decode_err)?,
        status: IdentityStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad identity status: {status_raw}")))?,
        unbound_at: row_opt_ts(row, "unbound_at")?,
        active_slot_key: row.try_get("", "active_slot_key").map_err(decode_err)?,
        meta_json: row.try_get("", "meta_json").map_err(decode_err)?,
        created_at: row_ts(row, "created_at")?,
        created_by_id: row.try_get("", "created_by_id").map_err(decode_err)?,
        created_by_type: row.try_get("", "created_by_type").map_err(decode_err)?,
        updated_at: row_ts(row, "updated_at")?,
        updated_by_id: row.try_get("", "updated_by_id").map_err(decode_err)?,
        updated_by_type: row.try_get("", "updated_by_type").map_err(decode_err)?,
        deleted_at: row_opt_ts(row, "deleted_at")?,
        deleted_by_id: row.try_get("", "deleted_by_id").map_err(decode_err)?,
        deleted_by_type: row.try_get("", "deleted_by_type").map_err(decode_err)?,
    })
}

pub(super) fn decode_credential(row: &QueryResult) -> Result<UserCredential, IdentityError> {
    let type_raw: String = row.try_get("", "credential_type").map_err(decode_err)?;
    let status_raw: String = row.try_get("", "status").map_err(decode_err)?;
    Ok(UserCredential {
        id: row.try_get("", "id").map_err(decode_err)?,
        user_id: row.try_get("", "user_id").map_err(decode_err)?,
        credential_type: CredentialType::parse(&type_raw)
            .ok_or_else(|| corrupt(format!("bad credential_type: {type_raw}")))?,
        label: row.try_get("", "label").map_err(decode_err)?,
        key_prefix: row.try_get("", "key_prefix").map_err(decode_err)?,
        secret_hash: row.try_get("", "secret_hash").map_err(decode_err)?,
        secret_enc: row.try_get("", "secret_enc").map_err(decode_err)?,
        public_data_json: row.try_get("", "public_data_json").map_err(decode_err)?,
        status: CredentialStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad credential status: {status_raw}")))?,
        is_must_rotate: row_bool(row, "is_must_rotate")?,
        active_singleton_key: row
            .try_get("", "active_singleton_key")
            .map_err(decode_err)?,
        lookup_hash: row.try_get("", "lookup_hash").map_err(decode_err)?,
        last_used_at: row_opt_ts(row, "last_used_at")?,
        expires_at: row_opt_ts(row, "expires_at")?,
        revoked_at: row_opt_ts(row, "revoked_at")?,
        created_at: row_ts(row, "created_at")?,
        created_by_id: row.try_get("", "created_by_id").map_err(decode_err)?,
        created_by_type: row.try_get("", "created_by_type").map_err(decode_err)?,
        updated_at: row_ts(row, "updated_at")?,
        updated_by_id: row.try_get("", "updated_by_id").map_err(decode_err)?,
        updated_by_type: row.try_get("", "updated_by_type").map_err(decode_err)?,
        deleted_at: row_opt_ts(row, "deleted_at")?,
        deleted_by_id: row.try_get("", "deleted_by_id").map_err(decode_err)?,
        deleted_by_type: row.try_get("", "deleted_by_type").map_err(decode_err)?,
    })
}
