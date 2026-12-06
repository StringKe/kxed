//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::roster::record;
use super::tables::{membership, tenant, user};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant, FlyActor, ManagerFacts,
    ManagerGuard, MemberRecord, DEFAULT_TENANT,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbBackend, EntityTrait, JoinType, QueryFilter,
    QueryOrder, QuerySelect, RelationDef, Set, SqlErr, TransactionTrait,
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
            Ok(_) => Ok(true),
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                Ok(false)
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    /// 单组织默认入口：修改默认组织（`"default"`）成员角色。
    pub async fn update_member(
        &self,
        user: i64,
        role: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role, manager_guard)
            .await
    }

    /// 改角色，守卫与结局见 `AccountAdmin::update_member_in_tenant`。
    pub async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        if !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        self.guarded_change(user, tenant, Some(role), manager_guard)
            .await
    }

    /// 单组织默认入口：从默认组织（`"default"`）移出成员。
    pub async fn remove_member(
        &self,
        user: i64,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        self.remove_member_in_tenant(user, DEFAULT_TENANT, manager_guard)
            .await
    }

    /// 移出租户，守卫与结局见 `AccountAdmin::remove_member_in_tenant`。
    pub async fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        self.guarded_change(user, tenant, None, manager_guard).await
    }

    /// `role` 为新角色，`None` 是移出。锁按同一顺序取：先按 user_id 锁至多两个管理员行，再按 user_id 锁目标行与调用者行，并发的改动不互相死锁，后到的一次读到前一次提交后的成员表。
    /// 判定只要知道目标之外还有没有管理员，两行就够；SQLite 没有行锁，先用一条写语句取得库的写锁。
    async fn guarded_change(
        &self,
        user: i64,
        tenant: &str,
        role: Option<&str>,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        let managers = manager_guard.managers();
        let row = Condition::all()
            .add(membership::Column::UserId.eq(user))
            .add(membership::Column::TenantId.eq(tenant));
        let txn = self.db.begin().await.map_err(unavailable)?;
        if txn.get_database_backend() == DbBackend::Sqlite {
            membership::Entity::update_many()
                .col_expr(
                    membership::Column::Role,
                    Expr::col(membership::Column::Role),
                )
                .filter(row.clone())
                .exec(&txn)
                .await
                .map_err(unavailable)?;
        }
        let holders: Vec<i64> = match managers.is_empty() {
            true => Vec::new(),
            false => membership::Entity::find()
                .select_only()
                .column(membership::Column::UserId)
                .filter(membership::Column::TenantId.eq(tenant))
                .filter(membership::Column::Role.is_in(managers.iter().copied()))
                .order_by_asc(membership::Column::UserId)
                .limit(2)
                .lock_exclusive()
                .into_tuple::<i64>()
                .all(&txn)
                .await
                .map_err(unavailable)?,
        };
        let actor = manager_guard.actor().map(FlyActor::id);
        let ids = [Some(user), actor].into_iter().flatten();
        let locked = membership::Entity::find()
            .filter(membership::Column::TenantId.eq(tenant))
            .filter(membership::Column::UserId.is_in(ids))
            .order_by_asc(membership::Column::UserId)
            .lock_exclusive()
            .all(&txn)
            .await
            .map_err(unavailable)?;
        let role_of = |id: i64| {
            locked
                .iter()
                .find(|row| row.user_id == id)
                .map(|row| row.role.as_str())
        };
        let target = role_of(user).ok_or(AccountError::NotMember)?;
        let facts = ManagerFacts {
            target,
            other_manager: holders.iter().any(|holder| *holder != user),
            actor_role: actor.and_then(role_of),
        };
        if let Err(error) = manager_guard.check(user, role, facts) {
            txn.rollback().await.map_err(unavailable)?;
            return Err(error);
        }
        match role {
            Some(role) => membership::Entity::update_many()
                .col_expr(membership::Column::Role, Expr::val(role))
                .filter(row)
                .exec(&txn)
                .await
                .map(drop),
            None => membership::Entity::delete_many()
                .filter(row)
                .exec(&txn)
                .await
                .map(drop),
        }
        .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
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
}
