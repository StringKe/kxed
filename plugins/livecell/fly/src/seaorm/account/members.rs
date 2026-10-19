//! 管理面的租户查询与成员管理。成员角色是租户与行级授权的唯一依据。

use super::roster::record;
use super::tables::{membership, tenant, user};
use super::{unavailable, SeaOrmAccountService};
use crate::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, AccountTenant, MemberChange,
    MemberRecord,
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

    /// 返回是否新加了成员关系，已存在时保留原角色并返回 `false`；改角色用 [`Self::set_role`]。成员表没有外键，租户是否存在由调用方先确认。
    /// 冲突按主键唯一约束判定：MySQL 驱动报告匹配行数，`ON DUPLICATE KEY` 的写法分不出新加与已存在。
    pub async fn add_member(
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

    /// 先用一条写语句锁住管理者行与目标行（SQLite 上它取得写锁），再按锁定读数一遍，最后改动；
    /// 并发的另一次改动排在后面，读到的是前一次提交后的成员表。
    pub async fn change_member(
        &self,
        user: i64,
        tenant: &str,
        change: MemberChange<'_>,
        managers: &[&str],
    ) -> Result<bool, AccountError> {
        if let MemberChange::Role(role) = change {
            if !is_valid_account_name(role) {
                return Err(AccountError::InvalidName);
            }
        }
        let involved = Condition::any()
            .add(membership::Column::Role.is_in(managers.iter().copied()))
            .add(membership::Column::UserId.eq(user));
        let txn = self.db.begin().await.map_err(unavailable)?;
        membership::Entity::update_many()
            .col_expr(
                membership::Column::Role,
                Expr::col(membership::Column::Role),
            )
            .filter(membership::Column::TenantId.eq(tenant))
            .filter(involved.clone())
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        let rows = membership::Entity::find()
            .filter(membership::Column::TenantId.eq(tenant))
            .filter(involved)
            .lock_exclusive()
            .all(&txn)
            .await
            .map_err(unavailable)?;
        let Some(target) = rows.iter().find(|row| row.user_id == user) else {
            return Err(AccountError::NotMember);
        };
        let manages = |role: &str| managers.contains(&role);
        let others = rows
            .iter()
            .filter(|row| row.user_id != user && manages(&row.role))
            .count();
        let stays = matches!(change, MemberChange::Role(role) if manages(role));
        if manages(&target.role) && others == 0 && !stays {
            txn.rollback().await.map_err(unavailable)?;
            return Ok(false);
        }
        let row = Condition::all()
            .add(membership::Column::UserId.eq(user))
            .add(membership::Column::TenantId.eq(tenant));
        match change {
            MemberChange::Role(role) => membership::Entity::update_many()
                .col_expr(membership::Column::Role, Expr::val(role))
                .filter(row)
                .exec(&txn)
                .await
                .map(drop),
            MemberChange::Remove => membership::Entity::delete_many()
                .filter(row)
                .exec(&txn)
                .await
                .map(drop),
        }
        .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        Ok(true)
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

    /// 成员行与账户行一条内连接读出，`LIMIT` 作用在连接之后：没有账户行的成员行不占这一页的名额，翻页不会漏掉后面的成员。
    /// 按迁移建的 `(tenant_id, user_id)` 索引顺序读，不扫整张成员表。
    pub async fn list_members(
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

    /// 没有成员关系返回 `None`。业务 service 每次操作都应重新读取。
    pub async fn role(&self, user: i64, tenant: &str) -> Result<Option<String>, AccountError> {
        let found = membership::Entity::find_by_id((user, tenant.to_owned()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.role))
    }
}
