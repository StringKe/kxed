//! `SqlIdentityStore` 租户表（`<p>_tenants`）操作与 `TenancyStore` 契约实现。

use super::SqlIdentityStore;
use super::codec::{opt_ts_val, row_count, ts_val};
use super::codec_extra::decode_tenant;
use super::error::{is_unique_violation, map_db_err, map_unavailable};
use crate::identity::error::IdentityError;
use crate::identity::model::{MembershipRecord, TenantInvitationRecord, TenantRecord};
use crate::identity::store::{PageResult, TenancyStore, TenantSortBy};
use crate::seaorm::sql::{placeholders, statement};
use kxed_core::auth::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

const TENANTS_COLS: &str = "id, realm_id, name, status, status_reason, lock_version, created_at, \
    created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, \
    deleted_by_id, deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内创建租户（主键已存在时返回 `Ok(false)`）。
    pub async fn create_tenant_in_tx(
        &self,
        tx: &DatabaseTransaction,
        tenant: TenantRecord,
    ) -> Result<bool, IdentityError> {
        self.create_tenant_on(tx, tenant).await
    }

    /// 在外部事务内更新租户信息（校验 `lock_version` 并自增 1）。
    pub async fn update_tenant_in_tx(
        &self,
        tx: &DatabaseTransaction,
        tenant: TenantRecord,
    ) -> Result<TenantRecord, IdentityError> {
        self.update_tenant_on(tx, tenant).await
    }

    async fn create_tenant_on(
        &self,
        conn: &impl ConnectionTrait,
        t: TenantRecord,
    ) -> Result<bool, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({TENANTS_COLS}) VALUES ({})",
            self.tables.tenants,
            placeholders(15)
        );
        let vals: Vec<Value> = vec![
            t.id.into(),
            t.realm_id.into(),
            t.name.into(),
            t.status.as_str().into(),
            t.status_reason.into(),
            t.lock_version.into(),
            ts_val(backend, t.created_at),
            t.created_by_id.into(),
            t.created_by_type.into(),
            ts_val(backend, t.updated_at),
            t.updated_by_id.into(),
            t.updated_by_type.into(),
            opt_ts_val(backend, t.deleted_at),
            t.deleted_by_id.into(),
            t.deleted_by_type.into(),
        ];
        match conn.execute_raw(statement(backend, &sql, vals)).await {
            Ok(_) => Ok(true),
            Err(err) if is_unique_violation(&err) => Ok(false),
            Err(err) => Err(map_db_err(err, &self.tables)),
        }
    }

    async fn update_tenant_on(
        &self,
        conn: &impl ConnectionTrait,
        mut t: TenantRecord,
    ) -> Result<TenantRecord, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET realm_id = ?, name = ?, status = ?, status_reason = ?, \
             lock_version = lock_version + 1, updated_at = ?, updated_by_id = ?, \
             updated_by_type = ?, deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? \
             WHERE id = ? AND lock_version = ?",
            self.tables.tenants
        );
        let vals: Vec<Value> = vec![
            t.realm_id.clone().into(),
            t.name.clone().into(),
            t.status.as_str().into(),
            t.status_reason.clone().into(),
            ts_val(backend, t.updated_at),
            t.updated_by_id.into(),
            t.updated_by_type.clone().into(),
            opt_ts_val(backend, t.deleted_at),
            t.deleted_by_id.into(),
            t.deleted_by_type.clone().into(),
            t.id.clone().into(),
            t.lock_version.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            let exists_sql = format!("SELECT id FROM {} WHERE id = ?", self.tables.tenants);
            let exists = conn
                .query_one_raw(statement(backend, &exists_sql, vec![t.id.clone().into()]))
                .await
                .map_err(map_unavailable)?
                .is_some();
            return if exists {
                Err(IdentityError::Conflict(
                    "tenant lock_version mismatch".to_owned(),
                ))
            } else {
                Err(IdentityError::NotFound("tenant not found".to_owned()))
            };
        }
        t.lock_version += 1;
        Ok(t)
    }

    async fn list_tenants_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: Option<&str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<TenantRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let mut vals: Vec<Value> = Vec::new();
        let where_sql = if let Some(realm) = realm_id {
            vals.push(realm.into());
            "WHERE deleted_at IS NULL AND realm_id = ?"
        } else {
            "WHERE deleted_at IS NULL"
        };
        let count_sql = format!("SELECT COUNT(*) FROM {} {where_sql}", self.tables.tenants);
        let total = conn
            .query_one_raw(statement(backend, &count_sql, vals.clone()))
            .await
            .map_err(map_unavailable)?
            .as_ref()
            .map(row_count)
            .transpose()?
            .unwrap_or(0);
        let order_sql = match sort {
            TenantSortBy::IdAsc => "ORDER BY id ASC",
            TenantSortBy::IdDesc => "ORDER BY id DESC",
            TenantSortBy::NameAsc => "ORDER BY name ASC, id ASC",
            TenantSortBy::NameDesc => "ORDER BY name DESC, id DESC",
        };
        vals.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
        vals.push(i64::try_from(offset).unwrap_or(i64::MAX).into());
        let page_sql = format!(
            "SELECT {TENANTS_COLS} FROM {} {where_sql} {order_sql} LIMIT ? OFFSET ?",
            self.tables.tenants
        );
        let rows = conn
            .query_all_raw(statement(backend, &page_sql, vals))
            .await
            .map_err(map_unavailable)?;
        let items = rows
            .iter()
            .map(decode_tenant)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PageResult { items, total })
    }
}

impl TenancyStore for SqlIdentityStore {
    fn create_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move { self.create_tenant_on(&self.db, tenant).await })
    }

    fn find_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantRecord>, IdentityError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT {TENANTS_COLS} FROM {} WHERE id = ? AND deleted_at IS NULL",
                self.tables.tenants
            );
            let row = self
                .db
                .query_one_raw(statement(backend, &sql, vec![tenant_id.into()]))
                .await
                .map_err(map_unavailable)?;
            row.as_ref().map(decode_tenant).transpose()
        })
    }

    fn update_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<TenantRecord, IdentityError>> {
        Box::pin(async move { self.update_tenant_on(&self.db, tenant).await })
    }

    fn list_tenants<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<TenantRecord>, IdentityError>> {
        Box::pin(async move {
            self.list_tenants_on(&self.db, realm_id, sort, offset, limit)
                .await
        })
    }

    fn add_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move { self.add_membership_on(&self.db, membership).await })
    }

    fn update_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<MembershipRecord, IdentityError>> {
        Box::pin(async move { self.update_membership_on(&self.db, membership).await })
    }

    fn find_active_membership<'a>(
        &'a self,
        tenant_id: &'a str,
        user_id: i64,
    ) -> BoxFuture<'a, Result<Option<MembershipRecord>, IdentityError>> {
        Box::pin(async move {
            self.find_active_membership_on(&self.db, tenant_id, user_id)
                .await
        })
    }

    fn list_memberships_by_user(
        &self,
        user_id: i64,
    ) -> BoxFuture<'_, Result<Vec<MembershipRecord>, IdentityError>> {
        Box::pin(async move { self.list_memberships_by_user_on(&self.db, user_id).await })
    }

    fn list_memberships_by_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<MembershipRecord>, IdentityError>> {
        Box::pin(async move {
            self.list_memberships_by_tenant_on(&self.db, tenant_id, offset, limit)
                .await
        })
    }

    fn count_active_members_with_roles<'a>(
        &'a self,
        tenant_id: &'a str,
        roles: &'a [String],
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move {
            self.count_active_members_with_roles_on(&self.db, tenant_id, roles)
                .await
        })
    }

    fn insert_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        Box::pin(async move { self.insert_tenant_invitation_on(&self.db, invitation).await })
    }

    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantInvitationRecord>, IdentityError>> {
        Box::pin(async move {
            self.find_tenant_invitation_by_hash_on(&self.db, token_hash)
                .await
        })
    }

    fn update_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        Box::pin(async move { self.update_tenant_invitation_on(&self.db, invitation).await })
    }
}
