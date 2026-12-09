//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::roster::record;
use super::tables::{membership, tenant, user};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant, MemberRecord,
    MembershipChange, DEFAULT_TENANT,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationDef, Set, SqlErr, TransactionTrait,
};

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

    pub async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let mut query = tenant::Entity::find().order_by_asc(tenant::Column::Id);
        if let Some(after) = after {
            query = query.filter(tenant::Column::Id.gt(after));
        }
        let rows = query
            .limit(limit)
            .all(&self.db)
            .await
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
    /// 成员表没有外键，账户行在事务里加锁核对，查到之后被删除的账户返回 `NotFound`；任何一步失败租户都一并回滚，不留下没有管理员的空租户。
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
        let account = user::Entity::find_by_id(user)
            .lock_exclusive()
            .one(&txn)
            .await
            .map_err(unavailable)?;
        if account.is_none() {
            txn.rollback().await.map_err(unavailable)?;
            return Err(AccountError::NotFound);
        }
        let row = tenant::ActiveModel {
            id: Set(id.to_owned()),
            name: Set(name.to_owned()),
        };
        match tenant::Entity::insert(row)
            .exec_without_returning(&txn)
            .await
        {
            Ok(_) => {}
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                txn.rollback().await.map_err(unavailable)?;
                return Ok(false);
            }
            Err(error) => return Err(unavailable(error)),
        }
        let member = membership::ActiveModel {
            user_id: Set(user),
            tenant_id: Set(id.to_owned()),
            role: Set(role.to_owned()),
        };
        membership::Entity::insert(member)
            .exec_without_returning(&txn)
            .await
            .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        self.notify_membership(MembershipChange::Added {
            user_id: user,
            tenant_id: id.to_owned(),
            role: role.to_owned(),
        })
        .await;
        Ok(true)
    }

    /// 单组织默认入口：向默认组织（`"default"`）加入成员。
    pub async fn add_member(&self, user: i64, role: &str) -> Result<bool, AccountError> {
        self.add_member_in_tenant(user, DEFAULT_TENANT, role).await
    }

    /// 返回是否新加了成员关系，已存在时保留原角色并返回 `false`；改角色用 [`Self::update_member_in_tenant`]。成员表没有外键，租户是否存在由调用方先确认。
    /// 冲突按主键唯一约束判定：MySQL 驱动报告匹配行数，`ON DUPLICATE KEY` 的写法分不出新加与已存在。
    pub async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(tenant) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        let row = membership::ActiveModel {
            user_id: Set(user),
            tenant_id: Set(tenant.to_owned()),
            role: Set(role.to_owned()),
        };
        match membership::Entity::insert(row)
            .exec_without_returning(&self.db)
            .await
        {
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

    /// 单组织默认入口：修改默认组织（`"default"`）成员角色。
    pub async fn update_member(&self, user: i64, role: &str) -> Result<(), AccountError> {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role)
            .await
    }

    /// 改成员角色（纯数据操作，权限校验由调用方经 `kxed_core::auth::Authorizer` 统一承担）。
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
        let row = Condition::all()
            .add(membership::Column::UserId.eq(user))
            .add(membership::Column::TenantId.eq(tenant));
        let res = membership::Entity::update_many()
            .col_expr(membership::Column::Role, Expr::val(role))
            .filter(row)
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        if res.rows_affected == 0 {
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

    /// 单组织默认入口：从默认组织（`"default"`）移出成员。
    pub async fn remove_member(&self, user: i64) -> Result<(), AccountError> {
        self.remove_member_in_tenant(user, DEFAULT_TENANT).await
    }

    /// 移出租户成员（纯数据操作，权限校验由调用方经 `kxed_core::auth::Authorizer` 统一承担）。
    pub async fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<(), AccountError> {
        let previous_role = self.find_role_in_tenant(user, tenant).await?;
        let row = Condition::all()
            .add(membership::Column::UserId.eq(user))
            .add(membership::Column::TenantId.eq(tenant));
        let res = membership::Entity::delete_many()
            .filter(row)
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        if res.rows_affected == 0 {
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

    /// 单组织默认入口：列出默认组织（`"default"`）的成员。
    pub async fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
            .await
    }

    /// 成员行与账户行一条内连接读出，`LIMIT` 作用在连接之后：没有账户行的成员行不占这一页的名额，翻页不会漏掉后面的成员。
    /// 按迁移建的 `(tenant_id, user_id)` 索引顺序读，不扫整张成员表。
    pub async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let account: RelationDef = membership::Entity::belongs_to(user::Entity)
            .from(membership::Column::UserId)
            .to(user::Column::Id)
            .into();
        let mut rows = membership::Entity::find()
            .join(JoinType::InnerJoin, account)
            .filter(membership::Column::TenantId.eq(tenant))
            .order_by_asc(membership::Column::UserId);
        if let Some(after) = after {
            rows = rows.filter(membership::Column::UserId.gt(after));
        }
        let rows = rows
            .limit(limit)
            .select_also(user::Entity)
            .all(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .filter_map(|(member, account)| {
                Some(MemberRecord {
                    account: record(account?),
                    role: member.role,
                })
            })
            .collect())
    }

    /// 单组织默认入口：查询用户在默认组织（`"default"`）中的角色。
    pub async fn find_role(&self, user: i64) -> Result<Option<String>, AccountError> {
        self.find_role_in_tenant(user, DEFAULT_TENANT).await
    }

    /// 没有成员关系返回 `None`。业务 service 每次操作都应重新读取。
    pub async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        let found = membership::Entity::find_by_id((user, tenant.to_owned()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.role))
    }

    async fn has_role_in_any_tenant(&self, user: i64, role: &str) -> Result<bool, AccountError> {
        let found = membership::Entity::find()
            .filter(membership::Column::UserId.eq(user))
            .filter(membership::Column::Role.eq(role))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.is_some())
    }

    /// 读取全部成员关系 `(user_id, tenant_id, role)`，供启动期将既有成员一次性同步至授权实体存储。
    pub async fn list_all_memberships(&self) -> Result<Vec<(i64, String, String)>, AccountError> {
        let rows = membership::Entity::find()
            .order_by_asc(membership::Column::UserId)
            .order_by_asc(membership::Column::TenantId)
            .all(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|row| (row.user_id, row.tenant_id, row.role))
            .collect())
    }
}
