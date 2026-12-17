//! 管理面的成员增删改与角色查询。成员角色是租户与行级授权的唯一依据。

use super::tables::{decode_row, MembershipCol, MembershipRow};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, MembershipChange, DEFAULT_TENANT,
};
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query};
use sea_orm::{ConnectionTrait, SqlErr};

impl SeaOrmAccountService {
    pub async fn add_member(&self, user: i64, role: &str) -> Result<bool, AccountError> {
        self.add_member_in_tenant(user, DEFAULT_TENANT, role).await
    }

    pub async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(tenant) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        let mut insert = Query::insert();
        insert
            .into_table(self.tables.memberships_iden())
            .columns([
                MembershipCol::UserId,
                MembershipCol::TenantId,
                MembershipCol::Role,
            ])
            .values_panic([user.into(), tenant.into(), role.into()]);
        match self.db.execute(&insert).await {
            Ok(_) => {
                self.notify_membership(MembershipChange::Added {
                    user_id: user,
                    tenant_id: tenant.to_owned(),
                    role: role.to_owned(),
                })
                .await;
                Ok(true)
            }
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                Ok(false)
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    pub async fn update_member(&self, user: i64, role: &str) -> Result<(), AccountError> {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role)
            .await
    }

    pub async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        if !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        let previous_role = self.find_role_in_tenant(user, tenant).await?;
        let mut update = Query::update();
        update
            .table(self.tables.memberships_iden())
            .value(MembershipCol::Role, role)
            .and_where(Expr::col(MembershipCol::UserId).eq(user))
            .and_where(Expr::col(MembershipCol::TenantId).eq(tenant));
        let res = self.db.execute(&update).await.map_err(unavailable)?;
        if res.rows_affected() == 0 {
            return Err(AccountError::NotMember);
        }
        if let Some(previous_role) = previous_role {
            let previous_role_still_held = if previous_role == role {
                true
            } else {
                self.has_role_in_any_tenant(user, &previous_role).await?
            };
            self.notify_membership(MembershipChange::Updated {
                user_id: user,
                tenant_id: tenant.to_owned(),
                previous_role,
                role: role.to_owned(),
                previous_role_still_held,
            })
            .await;
        }
        Ok(())
    }

    pub async fn remove_member(&self, user: i64) -> Result<(), AccountError> {
        self.remove_member_in_tenant(user, DEFAULT_TENANT).await
    }

    pub async fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<(), AccountError> {
        let previous_role = self.find_role_in_tenant(user, tenant).await?;
        let mut delete = Query::delete();
        delete
            .from_table(self.tables.memberships_iden())
            .and_where(Expr::col(MembershipCol::UserId).eq(user))
            .and_where(Expr::col(MembershipCol::TenantId).eq(tenant));
        let res = self.db.execute(&delete).await.map_err(unavailable)?;
        if res.rows_affected() == 0 {
            return Err(AccountError::NotMember);
        }
        if let Some(previous_role) = previous_role {
            let previous_role_still_held =
                self.has_role_in_any_tenant(user, &previous_role).await?;
            self.notify_membership(MembershipChange::Removed {
                user_id: user,
                tenant_id: tenant.to_owned(),
                previous_role,
                previous_role_still_held,
            })
            .await;
        }
        Ok(())
    }

    pub async fn find_role(&self, user: i64) -> Result<Option<String>, AccountError> {
        self.find_role_in_tenant(user, DEFAULT_TENANT).await
    }

    pub async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        let query = Query::select()
            .column(MembershipCol::Role)
            .from(self.tables.memberships_iden())
            .and_where(Expr::col(MembershipCol::UserId).eq(user))
            .and_where(Expr::col(MembershipCol::TenantId).eq(tenant))
            .to_owned();
        let row = self.db.query_one(&query).await.map_err(unavailable)?;
        row.map(|row| row.try_get_by_index::<String>(0))
            .transpose()
            .map_err(unavailable)
    }

    async fn has_role_in_any_tenant(&self, user: i64, role: &str) -> Result<bool, AccountError> {
        let query = Query::select()
            .column(MembershipCol::TenantId)
            .from(self.tables.memberships_iden())
            .and_where(Expr::col(MembershipCol::UserId).eq(user))
            .and_where(Expr::col(MembershipCol::Role).eq(role))
            .limit(1)
            .to_owned();
        let found = self.db.query_one(&query).await.map_err(unavailable)?;
        Ok(found.is_some())
    }

    /// 读取全部成员关系 `(user_id, tenant_id, role)`，供启动期将既有成员一次性同步至授权实体存储。
    pub async fn list_all_memberships(&self) -> Result<Vec<(i64, String, String)>, AccountError> {
        let query = Query::select()
            .columns([
                MembershipCol::UserId,
                MembershipCol::TenantId,
                MembershipCol::Role,
            ])
            .from(self.tables.memberships_iden())
            .order_by(MembershipCol::UserId, Order::Asc)
            .order_by(MembershipCol::TenantId, Order::Asc)
            .to_owned();
        let rows: Vec<MembershipRow> = self
            .db
            .query_all(&query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|row| (row.user_id, row.tenant_id, row.role))
            .collect())
    }
}
