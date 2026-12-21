//! 旧 Fly 5 表只读行模型与显式列投影读取器。

use super::catalog::{map_err, row_bool};
use crate::identity::error::IdentityError;
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection};

pub(super) struct LegacyUserRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub stamp: String,
    pub disabled: bool,
    pub must_change_password: bool,
    pub totp_secret: Option<String>,
    pub totp_pending: Option<String>,
    pub totp_pending_expires: i64,
    pub totp_last_step: i64,
}

pub(super) struct LegacyTenantRow {
    pub id: String,
    pub name: String,
}

pub(super) struct LegacyMembershipRow {
    pub user_id: i64,
    pub tenant_id: String,
    pub role: String,
}

pub(super) struct LegacyRecoveryRow {
    pub id: i64,
    pub user_id: i64,
    pub salt: String,
    pub code_hash: String,
    pub pending: bool,
}

pub(super) struct LegacyFlySnapshot {
    pub users: Vec<LegacyUserRow>,
    pub tenants: Vec<LegacyTenantRow>,
    pub memberships: Vec<LegacyMembershipRow>,
    pub recovery_codes: Vec<LegacyRecoveryRow>,
}

pub(super) async fn read_legacy_users(
    db: &DatabaseConnection,
    table: &str,
) -> Result<Vec<LegacyUserRow>, IdentityError> {
    let backend = db.get_database_backend();
    let sql = format!(
        "SELECT id, username, display_name, password_hash, stamp, disabled, \
         must_change_password, totp_secret, totp_pending, totp_pending_expires, totp_last_step \
         FROM {table} ORDER BY id ASC"
    );
    let rows = db
        .query_all_raw(statement(backend, &sql, vec![]))
        .await
        .map_err(map_err)?;
    rows.iter()
        .map(|row| {
            Ok(LegacyUserRow {
                id: row.try_get("", "id").map_err(map_err)?,
                username: row.try_get("", "username").map_err(map_err)?,
                display_name: row.try_get("", "display_name").map_err(map_err)?,
                password_hash: row.try_get("", "password_hash").map_err(map_err)?,
                stamp: row.try_get("", "stamp").map_err(map_err)?,
                disabled: row_bool(row, "disabled")?,
                must_change_password: row_bool(row, "must_change_password")?,
                totp_secret: row.try_get("", "totp_secret").map_err(map_err)?,
                totp_pending: row.try_get("", "totp_pending").map_err(map_err)?,
                totp_pending_expires: row.try_get("", "totp_pending_expires").map_err(map_err)?,
                totp_last_step: row.try_get("", "totp_last_step").map_err(map_err)?,
            })
        })
        .collect()
}

pub(super) async fn read_legacy_tenants(
    db: &DatabaseConnection,
    table: &str,
) -> Result<Vec<LegacyTenantRow>, IdentityError> {
    let backend = db.get_database_backend();
    let rows = db
        .query_all_raw(statement(
            backend,
            &format!("SELECT id, name FROM {table} ORDER BY id ASC"),
            vec![],
        ))
        .await
        .map_err(map_err)?;
    rows.iter()
        .map(|r| {
            Ok(LegacyTenantRow {
                id: r.try_get("", "id").map_err(map_err)?,
                name: r.try_get("", "name").map_err(map_err)?,
            })
        })
        .collect()
}

pub(super) async fn read_legacy_memberships(
    db: &DatabaseConnection,
    table: &str,
) -> Result<Vec<LegacyMembershipRow>, IdentityError> {
    let backend = db.get_database_backend();
    let sql =
        format!("SELECT user_id, tenant_id, role FROM {table} ORDER BY tenant_id ASC, user_id ASC");
    let rows = db
        .query_all_raw(statement(backend, &sql, vec![]))
        .await
        .map_err(map_err)?;
    rows.iter()
        .map(|r| {
            Ok(LegacyMembershipRow {
                user_id: r.try_get("", "user_id").map_err(map_err)?,
                tenant_id: r.try_get("", "tenant_id").map_err(map_err)?,
                role: r.try_get("", "role").map_err(map_err)?,
            })
        })
        .collect()
}

pub(super) async fn read_legacy_recovery_codes(
    db: &DatabaseConnection,
    table: &str,
) -> Result<Vec<LegacyRecoveryRow>, IdentityError> {
    let backend = db.get_database_backend();
    let sql = format!("SELECT id, user_id, salt, code_hash, pending FROM {table} ORDER BY id ASC");
    let rows = db
        .query_all_raw(statement(backend, &sql, vec![]))
        .await
        .map_err(map_err)?;
    rows.iter()
        .map(|r| {
            Ok(LegacyRecoveryRow {
                id: r.try_get("", "id").map_err(map_err)?,
                user_id: r.try_get("", "user_id").map_err(map_err)?,
                salt: r.try_get("", "salt").map_err(map_err)?,
                code_hash: r.try_get("", "code_hash").map_err(map_err)?,
                pending: row_bool(r, "pending")?,
            })
        })
        .collect()
}
