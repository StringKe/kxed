//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::roster::record;
use super::tables::{decode_row, MembershipCol, MembershipRow, UserCol, UserRow};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, MemberRecord, MembershipChange,
    DEFAULT_TENANT,
};
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query};
use sea_orm::{ConnectionTrait, FromQueryResult, SqlErr};

#[derive(FromQueryResult)]
struct MemberJoinRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub stamp: String,
    pub disabled: bool,
    pub must_change_password: bool,
    pub challenge_failures: i64,
    pub challenge_window: i64,
    pub totp_secret: Option<String>,
    pub totp_pending: Option<String>,
    pub totp_pending_expires: i64,
    pub totp_last_step: i64,
    pub role: String,
}

impl From<MemberJoinRow> for MemberRecord {
    fn from(row: MemberJoinRow) -> Self {
        let role = row.role;
        let user = UserRow {
            id: row.id,
            username: row.username,
            display_name: row.display_name,
            password_hash: row.password_hash,
            stamp: row.stamp,
            disabled: row.disabled,
            must_change_password: row.must_change_password,
            challenge_failures: row.challenge_failures,
            challenge_window: row.challenge_window,
            totp_secret: row.totp_secret,
            totp_pending: row.totp_pending,
            totp_pending_expires: row.totp_pending_expires,
            totp_last_step: row.totp_last_step,
        };
        Self {
            account: record(user),
            role,
        }
    }
}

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

    pub async fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
            .await
    }

    /// 成员行与账户行一条内连接读出，`LIMIT` 作用在连接之后。
    pub async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let users = self.tables.users_iden();
        let memberships = self.tables.memberships_iden();
        let mut query = Query::select();
        for col in UserCol::ALL {
            query.column((users.clone(), col));
        }
        query
            .column((memberships.clone(), MembershipCol::Role))
            .from(memberships.clone())
            .inner_join(
                users.clone(),
                Expr::col((memberships.clone(), MembershipCol::UserId))
                    .equals((users, UserCol::Id)),
            )
            .and_where(Expr::col((memberships.clone(), MembershipCol::TenantId)).eq(tenant))
            .order_by((memberships.clone(), MembershipCol::UserId), Order::Asc)
            .limit(limit);
        if let Some(after) = after {
            query.and_where(Expr::col((memberships, MembershipCol::UserId)).gt(after));
        }
        let rows: Vec<MemberJoinRow> = self
            .db
            .query_all(&query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(MemberRecord::from).collect())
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
