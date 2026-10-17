//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::tables::{membership, tenant};
use super::{unavailable, SeaOrmAccountService};
use crate::account::{is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};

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

    /// 没有成员关系返回 `None`。业务 service 每次操作都应重新读取。
    pub async fn role(&self, user: i64, tenant: &str) -> Result<Option<String>, AccountError> {
        let found = membership::Entity::find_by_id((user, tenant.to_owned()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.role))
    }
}
