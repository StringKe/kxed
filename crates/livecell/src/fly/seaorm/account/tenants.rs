//! 管理面的租户查询与开通。

use super::tables::{decode_row, MembershipCol, TenantCol, TenantRow, UserCol};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant, MembershipChange,
};
use sea_orm::sea_query::{Expr, ExprTrait, LockType, Order, Query};
use sea_orm::{ConnectionTrait, DbBackend, SqlErr, TransactionTrait};

impl SeaOrmAccountService {
    pub async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        let query = Query::select()
            .columns([TenantCol::Id, TenantCol::Name])
            .from(self.tables.tenants_iden())
            .and_where(Expr::col(TenantCol::Id).eq(id))
            .to_owned();
        let found: Option<TenantRow> = self
            .db
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .map(decode_row)
            .transpose()
            .map_err(unavailable)?;
        Ok(found.map(|row| AccountTenant {
            id: row.id,
            name: row.name,
        }))
    }

    pub async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let mut query = Query::select();
        query
            .columns([TenantCol::Id, TenantCol::Name])
            .from(self.tables.tenants_iden())
            .order_by(TenantCol::Id, Order::Asc)
            .limit(limit);
        if let Some(after) = after {
            query.and_where(Expr::col(TenantCol::Id).gt(after));
        }
        let rows: Vec<TenantRow> = self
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
            .map(|row| AccountTenant {
                id: row.id,
                name: row.name,
            })
            .collect())
    }

    /// 建租户与它的第一个成员在同一个事务里提交，返回是否建成：租户已存在时什么都不改，返回 `false`。
    pub async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(id) || !is_valid_account_name(name) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut check_user = Query::select();
        check_user
            .column(UserCol::Id)
            .from(self.tables.users_iden())
            .and_where(Expr::col(UserCol::Id).eq(user));
        if txn.get_database_backend() != DbBackend::Sqlite {
            check_user.lock(LockType::Update);
        }
        let account = txn.query_one(&check_user).await.map_err(unavailable)?;
        if account.is_none() {
            txn.rollback().await.map_err(unavailable)?;
            return Err(AccountError::NotFound);
        }
        let mut insert_tenant = Query::insert();
        insert_tenant
            .into_table(self.tables.tenants_iden())
            .columns([TenantCol::Id, TenantCol::Name])
            .values_panic([id.into(), name.into()]);
        match txn.execute(&insert_tenant).await {
            Ok(_) => {}
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                txn.rollback().await.map_err(unavailable)?;
                return Ok(false);
            }
            Err(error) => return Err(unavailable(error)),
        }
        let mut insert_member = Query::insert();
        insert_member
            .into_table(self.tables.memberships_iden())
            .columns([
                MembershipCol::UserId,
                MembershipCol::TenantId,
                MembershipCol::Role,
            ])
            .values_panic([user.into(), id.into(), role.into()]);
        txn.execute(&insert_member).await.map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        self.notify_membership(MembershipChange::Added {
            user_id: user,
            tenant_id: id.to_owned(),
            role: role.to_owned(),
        })
        .await;
        Ok(true)
    }
}
