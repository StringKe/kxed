//! SQL 身份存储错误分类与映射：精确区分唯一约束冲突与存储不可用故障。

use crate::identity::error::IdentityError;
use crate::identity::store::IdentityTables;
use crate::seaorm::ErrorCause;
use sea_orm::DbErr;

/// 将底层数据库错误映射为稳定的 [`IdentityError`]（严禁将存储故障误报为 `Unauthenticated`）。
pub(super) fn map_db_err(err: DbErr, tables: &IdentityTables) -> IdentityError {
    if is_unique_violation(&err) {
        if is_identity_key_unique(&err, tables) {
            return IdentityError::IdentityAlreadyBound;
        }
        return IdentityError::Conflict(extract_conflict_summary(&err));
    }
    if is_write_conflict(&err) {
        return IdentityError::Conflict("tidb write conflict".to_owned());
    }
    let cause = ErrorCause::of(&err);
    IdentityError::AuthenticationUnavailable(cause.summary())
}

/// 识别 TiDB 乐观/悲观事务提交期写冲突码（`9007` / `8028`），避免误报为 503 存储不可用。
pub(super) fn is_write_conflict(err: &DbErr) -> bool {
    let cause = ErrorCause::of(err);
    let raw = err.to_string().to_ascii_lowercase();
    matches!(cause.code.as_deref(), Some("9007" | "8028"))
        || raw.contains("error 9007")
        || raw.contains("error 8028")
        || raw.contains("write conflict")
}

/// 映射只读查询或连接阶段数据库错误为 `AuthenticationUnavailable`。
pub(super) fn map_unavailable(err: DbErr) -> IdentityError {
    IdentityError::AuthenticationUnavailable(ErrorCause::of(&err).summary())
}

/// 识别 MySQL/TiDB (`1062` / `23000`)、PostgreSQL (`23505`) 与 SQLite (`2067` / `1555`) 唯一约束冲突。
pub(super) fn is_unique_violation(err: &DbErr) -> bool {
    let cause = ErrorCause::of(err);
    let raw = err.to_string().to_ascii_lowercase();
    match cause.code.as_deref() {
        Some("23505" | "2067" | "1555") => true,
        Some("23000") => raw.contains("1062") || raw.contains("duplicate entry"),
        _ => {
            raw.contains("duplicate entry")
                || raw.contains("error 1062")
                || raw.contains("unique constraint failed")
                || raw.contains("duplicate key value violates unique constraint")
        }
    }
}

/// 判断唯一冲突是否命中 `uk_uid_scope_type_key`（标识已被他人占用）。
pub(super) fn is_identity_key_unique(err: &DbErr, tables: &IdentityTables) -> bool {
    let raw = err.to_string().to_ascii_lowercase();
    let idx = tables.uk_uid_scope_type_key().to_ascii_lowercase();
    if raw.contains(&idx) || raw.contains("uk_uid_scope_type_key") {
        return true;
    }
    let tbl = tables.user_identities.to_ascii_lowercase();
    raw.contains(&format!("{tbl}.identifier_key"))
        || (raw.contains(&tbl)
            && raw.contains("scope_key")
            && raw.contains("identity_type")
            && raw.contains("identifier_key"))
}

fn extract_conflict_summary(err: &DbErr) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    for marker in [
        "uk_users_realm_public_id",
        "uk_uid_scope_type_erased_lock",
        "uk_uid_active_slot",
        "uk_ucred_singleton",
        "uk_ucred_lookup",
        "uk_usess_token_hash",
        "uk_usess_single_device",
        "uk_um_from_user",
        "uk_memberships_active",
        "uk_tinv_token_hash",
    ] {
        if lower.contains(marker) {
            return format!("{marker} violated");
        }
    }
    "unique constraint violated".to_owned()
}
