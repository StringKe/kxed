//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::roster::record;
use super::tables::{membership, tenant, user};
use super::{unavailable, SeaOrmAccountService};
use crate::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant, MemberRecord,
};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set};
use std::collections::HashMap;

impl SeaOrmAccountService {
    pub async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        let found = tenant::Entity::find_by_id(id.to_owned())
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| AccountTenant {
            id: row.id,
            name: row.name,
        }))
    }

    /// 成员关系已存在时保留原角色，返回 `Ok`；改角色用 [`Self::set_role`]。成员表没有外键，租户是否存在由调用方先确认。
    /// 租户 id 不合 [`is_valid_tenant_id`] 或角色不合 [`is_valid_account_name`] 返回 `InvalidName`。
    pub async fn add_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        if !is_valid_tenant_id(tenant) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        let row = membership::ActiveModel {
            user_id: Set(user),
            tenant_id: Set(tenant.to_owned()),
            role: Set(role.to_owned()),
        };
        membership::Entity::insert(row)
            .on_conflict_do_nothing()
            .exec_without_returning(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    /// 业务 service 每次操作都重新读角色，新角色在该账户的下一次操作时生效；不是成员返回 `NotMember`，角色不合 [`is_valid_account_name`] 返回 `InvalidName`。
    pub async fn set_role(&self, user: i64, tenant: &str, role: &str) -> Result<(), AccountError> {
        if !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        // 改成原角色时不改任何列，受影响行数不能当作存在性，单独判定。
        if self.role(user, tenant).await?.is_none() {
            return Err(AccountError::NotMember);
        }
        membership::Entity::update_many()
            .col_expr(membership::Column::Role, Expr::val(role))
            .filter(membership::Column::UserId.eq(user))
            .filter(membership::Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    /// 撤销后该账户在这个租户下的 session 在下一次校验时失效。返回是否删掉了成员关系，本来不是成员时为 `false`。
    pub async fn remove_member(&self, user: i64, tenant: &str) -> Result<bool, AccountError> {
        let deleted = membership::Entity::delete_many()
            .filter(membership::Column::UserId.eq(user))
            .filter(membership::Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(deleted.rows_affected > 0)
    }

    /// 先按账户 id 取这一页的成员行，再读这些账户行；第二条查询同样限定为这个租户的成员，两次读之间被移出的账户不出现。
    pub async fn list_members(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let mut rows = membership::Entity::find()
            .filter(membership::Column::TenantId.eq(tenant))
            .order_by_asc(membership::Column::UserId);
        if let Some(after) = after {
            rows = rows.filter(membership::Column::UserId.gt(after));
        }
        let rows = rows.limit(limit).all(&self.db).await.map_err(unavailable)?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let members = Query::select()
            .column(membership::Column::UserId)
            .from(membership::Entity)
            .and_where(membership::Column::TenantId.eq(tenant))
            .to_owned();
        let mut accounts: HashMap<i64, user::Model> = user::Entity::find()
            .filter(user::Column::Id.is_in(rows.iter().map(|row| row.user_id)))
            .filter(user::Column::Id.in_subquery(members))
            .all(&self.db)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(|row| (row.id, row))
            .collect();
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let account = accounts.remove(&row.user_id)?;
                Some(MemberRecord {
                    account: record(account),
                    role: row.role,
                })
            })
            .collect())
    }

    /// 没有成员关系返回 `None`。业务 service 每次操作都应重新读取。
    pub async fn role(&self, user: i64, tenant: &str) -> Result<Option<String>, AccountError> {
        let found = membership::Entity::find_by_id((user, tenant.to_owned()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.role))
    }
}
