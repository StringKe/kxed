//! `SqlIdentityStore` 租户成员关系表（`<p>_memberships`）显式列投影操作。

use super::SqlIdentityStore;
use super::codec::{opt_ts_val, row_count, ts_val};
use super::codec_extra::decode_membership;
use super::error::{is_unique_violation, map_db_err, map_unavailable};
use crate::identity::error::IdentityError;
use crate::identity::model::{MembershipRecord, MembershipStatus};
use crate::identity::store::PageResult;
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

const MEMBERSHIPS_COLS: &str = "id, tenant_id, user_id, role, status, active_membership_key, \
    created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type, \
    deleted_at, deleted_by_id, deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内新增租户成员关系（已是活跃成员返回 `Ok(false)`）。
    pub async fn add_membership_in_tx(
        &self,
        tx: &DatabaseTransaction,
        membership: MembershipRecord,
    ) -> Result<bool, IdentityError> {
        self.add_membership_on(tx, membership).await
    }

    /// 在外部事务内更新租户成员角色或软删移出。
    pub async fn update_membership_in_tx(
        &self,
        tx: &DatabaseTransaction,
        membership: MembershipRecord,
    ) -> Result<MembershipRecord, IdentityError> {
        self.update_membership_on(tx, membership).await
    }

    pub(super) async fn add_membership_on(
        &self,
        conn: &impl ConnectionTrait,
        m: MembershipRecord,
    ) -> Result<bool, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({MEMBERSHIPS_COLS}) VALUES ({})",
            self.tables.memberships,
            placeholders(15)
        );
        let vals: Vec<Value> = vec![
            m.id.into(),
            m.tenant_id.into(),
            m.user_id.into(),
            m.role.into(),
            m.status.as_str().into(),
            m.active_membership_key.into(),
            ts_val(backend, m.created_at),
            m.created_by_id.into(),
            m.created_by_type.into(),
            ts_val(backend, m.updated_at),
            m.updated_by_id.into(),
            m.updated_by_type.into(),
            opt_ts_val(backend, m.deleted_at),
            m.deleted_by_id.into(),
            m.deleted_by_type.into(),
        ];
        match conn.execute_raw(statement(backend, &sql, vals)).await {
            Ok(_) => Ok(true),
            Err(err) if is_unique_violation(&err) => Ok(false),
            Err(err) => Err(map_db_err(err, &self.tables)),
        }
    }

    pub(super) async fn update_membership_on(
        &self,
        conn: &impl ConnectionTrait,
        m: MembershipRecord,
    ) -> Result<MembershipRecord, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET tenant_id = ?, user_id = ?, role = ?, status = ?, \
             active_membership_key = ?, updated_at = ?, updated_by_id = ?, updated_by_type = ?, \
             deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? WHERE id = ?",
            self.tables.memberships
        );
        let vals: Vec<Value> = vec![
            m.tenant_id.clone().into(),
            m.user_id.into(),
            m.role.clone().into(),
            m.status.as_str().into(),
            m.active_membership_key.clone().into(),
            ts_val(backend, m.updated_at),
            m.updated_by_id.into(),
            m.updated_by_type.clone().into(),
            opt_ts_val(backend, m.deleted_at),
            m.deleted_by_id.into(),
            m.deleted_by_type.clone().into(),
            m.id.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            return Err(IdentityError::NotFound("membership not found".to_owned()));
        }
        Ok(m)
    }

    pub(super) async fn find_active_membership_on(
        &self,
        conn: &impl ConnectionTrait,
        tenant_id: &str,
        user_id: i64,
    ) -> Result<Option<MembershipRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {MEMBERSHIPS_COLS} FROM {} \
             WHERE tenant_id = ? AND user_id = ? AND status = ? AND deleted_at IS NULL",
            self.tables.memberships
        );
        let row = conn
            .query_one_raw(statement(
                backend,
                &sql,
                vec![
                    tenant_id.into(),
                    user_id.into(),
                    MembershipStatus::Active.as_str().into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_membership).transpose()
    }

    pub(super) async fn list_memberships_by_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
    ) -> Result<Vec<MembershipRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {MEMBERSHIPS_COLS} FROM {} \
             WHERE user_id = ? AND status = ? AND deleted_at IS NULL ORDER BY tenant_id ASC",
            self.tables.memberships
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &sql,
                vec![user_id.into(), MembershipStatus::Active.as_str().into()],
            ))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_membership).collect()
    }

    pub(super) async fn list_memberships_by_tenant_on(
        &self,
        conn: &impl ConnectionTrait,
        tenant_id: &str,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<MembershipRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let count_sql = format!(
            "SELECT COUNT(*) FROM {} WHERE tenant_id = ? AND status = ? AND deleted_at IS NULL",
            self.tables.memberships
        );
        let base = vec![tenant_id.into(), MembershipStatus::Active.as_str().into()];
        let total = conn
            .query_one_raw(statement(backend, &count_sql, base.clone()))
            .await
            .map_err(map_unavailable)?
            .as_ref()
            .map(row_count)
            .transpose()?
            .unwrap_or(0);
        let mut vals = base;
        vals.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
        vals.push(i64::try_from(offset).unwrap_or(i64::MAX).into());
        let page_sql = format!(
            "SELECT {MEMBERSHIPS_COLS} FROM {} \
             WHERE tenant_id = ? AND status = ? AND deleted_at IS NULL \
             ORDER BY user_id ASC LIMIT ? OFFSET ?",
            self.tables.memberships
        );
        let rows = conn
            .query_all_raw(statement(backend, &page_sql, vals))
            .await
            .map_err(map_unavailable)?;
        let items = rows
            .iter()
            .map(decode_membership)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PageResult { items, total })
    }

    pub(super) async fn count_active_members_with_roles_on(
        &self,
        conn: &impl ConnectionTrait,
        tenant_id: &str,
        roles: &[String],
    ) -> Result<u64, IdentityError> {
        if roles.is_empty() {
            return Ok(0);
        }
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT COUNT(*) FROM {} \
             WHERE tenant_id = ? AND status = ? AND deleted_at IS NULL AND role IN ({})",
            self.tables.memberships,
            placeholders(roles.len())
        );
        let mut vals: Vec<Value> = Vec::with_capacity(2 + roles.len());
        vals.push(tenant_id.into());
        vals.push(MembershipStatus::Active.as_str().into());
        for role in roles {
            vals.push(role.clone().into());
        }
        let row = conn
            .query_one_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        Ok(row.as_ref().map(row_count).transpose()?.unwrap_or(0))
    }
}
