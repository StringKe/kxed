//! 会话、认证流水、合并记录与多租户表行解码器。

use super::codec::{corrupt, decode_err, row_opt_ts, row_ts};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, IdentityType, MembershipRecord, MembershipStatus, SessionKind,
    TenantInvitationRecord, TenantInvitationStatus, TenantRecord, TenantStatus, UserMergeRecord,
    UserSession,
};
use sea_orm::QueryResult;

pub(super) fn decode_session(row: &QueryResult) -> Result<UserSession, IdentityError> {
    decode_session_prefixed(row, "")
}

pub(super) fn decode_session_prefixed(
    row: &QueryResult,
    p: &str,
) -> Result<UserSession, IdentityError> {
    let col = |name: &str| format!("{p}{name}");
    let kind_raw: String = row.try_get("", &col("session_kind")).map_err(decode_err)?;
    let amr_raw: String = row.try_get("", &col("amr_json")).map_err(decode_err)?;
    let amr: Vec<String> = serde_json::from_str(&amr_raw)
        .map_err(|err| corrupt(format!("bad session amr_json: {err}")))?;
    Ok(UserSession {
        id: row.try_get("", &col("id")).map_err(decode_err)?,
        user_id: row.try_get("", &col("user_id")).map_err(decode_err)?,
        realm_id: row.try_get("", &col("realm_id")).map_err(decode_err)?,
        session_kind: SessionKind::parse(&kind_raw)
            .ok_or_else(|| corrupt(format!("bad session_kind: {kind_raw}")))?,
        token_hash: row.try_get("", &col("token_hash")).map_err(decode_err)?,
        device_id: row.try_get("", &col("device_id")).map_err(decode_err)?,
        device_name: row.try_get("", &col("device_name")).map_err(decode_err)?,
        impersonator_user_id: row
            .try_get("", &col("impersonator_user_id"))
            .map_err(decode_err)?,
        tenant_id: row.try_get("", &col("tenant_id")).map_err(decode_err)?,
        amr,
        active_single_device_key: row
            .try_get("", &col("active_single_device_key"))
            .map_err(decode_err)?,
        last_seen_ip: row.try_get("", &col("last_seen_ip")).map_err(decode_err)?,
        last_seen_at: row_ts(row, &col("last_seen_at"))?,
        expires_at: row_ts(row, &col("expires_at"))?,
        absolute_expires_at: row_ts(row, &col("absolute_expires_at"))?,
        revoked_at: row_opt_ts(row, &col("revoked_at"))?,
        revoked_reason: row
            .try_get("", &col("revoked_reason"))
            .map_err(decode_err)?,
        created_at: row_ts(row, &col("created_at"))?,
    })
}

pub(super) fn decode_auth_event(row: &QueryResult) -> Result<AuthEventRecord, IdentityError> {
    Ok(AuthEventRecord {
        id: row.try_get("", "id").map_err(decode_err)?,
        realm_id: row.try_get("", "realm_id").map_err(decode_err)?,
        user_id: row.try_get("", "user_id").map_err(decode_err)?,
        session_id: row.try_get("", "session_id").map_err(decode_err)?,
        event_type: row.try_get("", "event_type").map_err(decode_err)?,
        identity_type: row.try_get("", "identity_type").map_err(decode_err)?,
        identifier_masked: row.try_get("", "identifier_masked").map_err(decode_err)?,
        failure_reason: row.try_get("", "failure_reason").map_err(decode_err)?,
        client_ip: row.try_get("", "client_ip").map_err(decode_err)?,
        user_agent: row.try_get("", "user_agent").map_err(decode_err)?,
        device_fp: row.try_get("", "device_fp").map_err(decode_err)?,
        occurred_at: row_ts(row, "occurred_at")?,
        created_at: row_ts(row, "created_at")?,
    })
}

pub(super) fn decode_merge(row: &QueryResult) -> Result<UserMergeRecord, IdentityError> {
    Ok(UserMergeRecord {
        id: row.try_get("", "id").map_err(decode_err)?,
        realm_id: row.try_get("", "realm_id").map_err(decode_err)?,
        from_user_id: row.try_get("", "from_user_id").map_err(decode_err)?,
        to_user_id: row.try_get("", "to_user_id").map_err(decode_err)?,
        evidence_type: row.try_get("", "evidence_type").map_err(decode_err)?,
        reason: row.try_get("", "reason").map_err(decode_err)?,
        merged_at: row_ts(row, "merged_at")?,
        created_by_id: row.try_get("", "created_by_id").map_err(decode_err)?,
        created_by_type: row.try_get("", "created_by_type").map_err(decode_err)?,
    })
}

pub(super) fn decode_tenant(row: &QueryResult) -> Result<TenantRecord, IdentityError> {
    let status_raw: String = row.try_get("", "status").map_err(decode_err)?;
    Ok(TenantRecord {
        id: row.try_get("", "id").map_err(decode_err)?,
        realm_id: row.try_get("", "realm_id").map_err(decode_err)?,
        name: row.try_get("", "name").map_err(decode_err)?,
        status: TenantStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad tenant status: {status_raw}")))?,
        status_reason: row.try_get("", "status_reason").map_err(decode_err)?,
        lock_version: row.try_get("", "lock_version").map_err(decode_err)?,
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

pub(super) fn decode_membership(row: &QueryResult) -> Result<MembershipRecord, IdentityError> {
    let status_raw: String = row.try_get("", "status").map_err(decode_err)?;
    Ok(MembershipRecord {
        id: row.try_get("", "id").map_err(decode_err)?,
        tenant_id: row.try_get("", "tenant_id").map_err(decode_err)?,
        user_id: row.try_get("", "user_id").map_err(decode_err)?,
        role: row.try_get("", "role").map_err(decode_err)?,
        status: MembershipStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad membership status: {status_raw}")))?,
        active_membership_key: row
            .try_get("", "active_membership_key")
            .map_err(decode_err)?,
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

pub(super) fn decode_invitation(
    row: &QueryResult,
) -> Result<TenantInvitationRecord, IdentityError> {
    let type_raw: String = row.try_get("", "identity_type").map_err(decode_err)?;
    let status_raw: String = row.try_get("", "status").map_err(decode_err)?;
    Ok(TenantInvitationRecord {
        id: row.try_get("", "id").map_err(decode_err)?,
        tenant_id: row.try_get("", "tenant_id").map_err(decode_err)?,
        realm_id: row.try_get("", "realm_id").map_err(decode_err)?,
        identity_type: IdentityType::parse(&type_raw)
            .ok_or_else(|| corrupt(format!("bad invitation identity_type: {type_raw}")))?,
        identifier_key: row.try_get("", "identifier_key").map_err(decode_err)?,
        role: row.try_get("", "role").map_err(decode_err)?,
        token_hash: row.try_get("", "token_hash").map_err(decode_err)?,
        status: TenantInvitationStatus::parse(&status_raw)
            .ok_or_else(|| corrupt(format!("bad invitation status: {status_raw}")))?,
        expires_at: row_ts(row, "expires_at")?,
        accepted_by_user_id: row.try_get("", "accepted_by_user_id").map_err(decode_err)?,
        accepted_at: row_opt_ts(row, "accepted_at")?,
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
