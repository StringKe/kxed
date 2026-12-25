//! `SqlIdentityStore` 租户一次性邀请表（`<p>_tenant_invitations`）显式列投影操作。

use super::SqlIdentityStore;
use super::codec::{opt_ts_val, ts_val};
use super::codec_extra::decode_invitation;
use super::error::{map_db_err, map_unavailable};
use crate::identity::error::IdentityError;
use crate::identity::model::TenantInvitationRecord;
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

const INVITATIONS_COLS: &str = "id, tenant_id, realm_id, identity_type, identifier_key, role, \
    token_hash, status, expires_at, accepted_by_user_id, accepted_at, created_at, created_by_id, \
    created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, \
    deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内写入租户一次性邀请记录。
    pub async fn insert_tenant_invitation_in_tx(
        &self,
        tx: &DatabaseTransaction,
        invitation: TenantInvitationRecord,
    ) -> Result<TenantInvitationRecord, IdentityError> {
        self.insert_tenant_invitation_on(tx, invitation).await
    }

    /// 在外部事务内更新租户邀请状态（接受、吊销或过期）。
    pub async fn update_tenant_invitation_in_tx(
        &self,
        tx: &DatabaseTransaction,
        invitation: TenantInvitationRecord,
    ) -> Result<TenantInvitationRecord, IdentityError> {
        self.update_tenant_invitation_on(tx, invitation).await
    }

    pub(super) async fn insert_tenant_invitation_on(
        &self,
        conn: &impl ConnectionTrait,
        inv: TenantInvitationRecord,
    ) -> Result<TenantInvitationRecord, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({INVITATIONS_COLS}) VALUES ({})",
            self.tables.tenant_invitations,
            placeholders(20)
        );
        let vals: Vec<Value> = vec![
            inv.id.into(),
            inv.tenant_id.clone().into(),
            inv.realm_id.clone().into(),
            inv.identity_type.as_db_str().into(),
            inv.identifier_key.clone().into(),
            inv.role.clone().into(),
            inv.token_hash.clone().into(),
            inv.status.as_str().into(),
            ts_val(backend, inv.expires_at),
            inv.accepted_by_user_id.into(),
            opt_ts_val(backend, inv.accepted_at),
            ts_val(backend, inv.created_at),
            inv.created_by_id.into(),
            inv.created_by_type.clone().into(),
            ts_val(backend, inv.updated_at),
            inv.updated_by_id.into(),
            inv.updated_by_type.clone().into(),
            opt_ts_val(backend, inv.deleted_at),
            inv.deleted_by_id.into(),
            inv.deleted_by_type.clone().into(),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(inv)
    }

    pub(super) async fn find_tenant_invitation_by_hash_on(
        &self,
        conn: &impl ConnectionTrait,
        token_hash: &str,
    ) -> Result<Option<TenantInvitationRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {INVITATIONS_COLS} FROM {} WHERE token_hash = ? AND deleted_at IS NULL",
            self.tables.tenant_invitations
        );
        let row = conn
            .query_one_raw(statement(backend, &sql, vec![token_hash.into()]))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_invitation).transpose()
    }

    pub(super) async fn update_tenant_invitation_on(
        &self,
        conn: &impl ConnectionTrait,
        inv: TenantInvitationRecord,
    ) -> Result<TenantInvitationRecord, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET tenant_id = ?, realm_id = ?, identity_type = ?, identifier_key = ?, \
             role = ?, token_hash = ?, status = ?, expires_at = ?, accepted_by_user_id = ?, \
             accepted_at = ?, updated_at = ?, updated_by_id = ?, updated_by_type = ?, \
             deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? WHERE id = ?",
            self.tables.tenant_invitations
        );
        let vals: Vec<Value> = vec![
            inv.tenant_id.clone().into(),
            inv.realm_id.clone().into(),
            inv.identity_type.as_db_str().into(),
            inv.identifier_key.clone().into(),
            inv.role.clone().into(),
            inv.token_hash.clone().into(),
            inv.status.as_str().into(),
            ts_val(backend, inv.expires_at),
            inv.accepted_by_user_id.into(),
            opt_ts_val(backend, inv.accepted_at),
            ts_val(backend, inv.updated_at),
            inv.updated_by_id.into(),
            inv.updated_by_type.clone().into(),
            opt_ts_val(backend, inv.deleted_at),
            inv.deleted_by_id.into(),
            inv.deleted_by_type.clone().into(),
            inv.id.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            return Err(IdentityError::NotFound("invitation not found".to_owned()));
        }
        Ok(inv)
    }
}
