//! 建表与管理面：建租户、建账户、加成员与导入既有 TOTP 密钥。登录页之外的账户来源（初始化、
//! 从旧系统迁移、后台开户）都经这里写入，密码哈希与密钥加密和登录路径用同一套实现。

use super::tables::{login_limit, membership, recovery_code, tenant, user};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::account::{AccountAdmin, AccountError, AdminFuture, NewAccount};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, DbErr, EntityTrait, QueryFilter, Schema, Set, SqlErr,
};

/// MySQL 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其他后端单独建索引。
async fn create<E: EntityTrait, C: ConnectionTrait>(db: &C, entity: E) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    let mut table = schema.create_table_from_entity(entity);
    table.if_not_exists();
    let mut indexes = schema.create_index_from_entity(entity);
    if backend == DbBackend::MySql {
        for index in &mut indexes {
            table.index(index);
        }
        indexes.clear();
    }
    db.execute(&table).await?;
    for mut index in indexes {
        db.execute(index.if_not_exists()).await?;
    }
    Ok(())
}

/// 唯一键冲突说明同名记录已存在，按 `Conflict` 返回，其余错误按存储不可用处理。
fn conflict_or_unavailable(error: DbErr) -> AccountError {
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        AccountError::Conflict
    } else {
        unavailable(error)
    }
}

impl SeaOrmAccountService {
    /// 已存在的表与索引保持不动。PostgreSQL 上并发 `CREATE TABLE IF NOT EXISTS` 同一张表会撞唯一约束，
    /// 应用经 [`SeaOrmAccountService::migrations`] 在迁移锁下执行。
    pub(crate) async fn create_tables<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
        create(db, tenant::Entity).await?;
        create(db, user::Entity).await?;
        create(db, membership::Entity).await?;
        create(db, login_limit::Entity).await?;
        create(db, recovery_code::Entity).await
    }

    /// 租户已存在时保留原名，返回 `Ok`。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<(), AccountError> {
        let row = tenant::ActiveModel {
            id: Set(id.to_owned()),
            name: Set(name.to_owned()),
        };
        tenant::Entity::insert(row)
            .on_conflict_do_nothing()
            .exec_without_returning(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    /// 返回新账户的 id，它就是 `Viewer::subject`。`password` 至少 `MIN_PASSWORD_CHARS` 个字符，用户名已被占用时返回 `Conflict`。
    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        let hash = self.passwords.hash(account.password).await?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let row = user::ActiveModel {
            username: Set(account.username.to_owned()),
            display_name: Set(account.display_name.to_owned()),
            password_hash: Set(hash),
            stamp: Set(stamp),
            challenge_failures: Set(0),
            challenge_window: Set(0),
            totp_secret: Set(None),
            totp_pending: Set(None),
            totp_pending_expires: Set(0),
            totp_last_step: Set(0),
            ..Default::default()
        };
        let inserted = user::Entity::insert(row)
            .exec(&self.db)
            .await
            .map_err(conflict_or_unavailable)?;
        Ok(inserted.last_insert_id)
    }

    pub async fn find_user(&self, username: &str) -> Result<Option<i64>, AccountError> {
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(username))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.id))
    }

    /// 成员关系已存在时保留原角色，返回 `Ok`。改角色先 `remove_member` 再加。
    pub async fn add_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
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

    /// 撤销后该账户在这个租户下的 session 在下一次校验时失效。
    pub async fn remove_member(&self, user: i64, tenant: &str) -> Result<(), AccountError> {
        membership::Entity::delete_many()
            .filter(membership::Column::UserId.eq(user))
            .filter(membership::Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    /// 成员角色是租户与行级授权的唯一依据；没有成员关系返回 `None`。业务 service 每次操作都应重新读取。
    pub async fn role(&self, user: i64, tenant: &str) -> Result<Option<String>, AccountError> {
        let found = membership::Entity::find_by_id((user, tenant.to_owned()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.role))
    }

    /// 把旧系统里已绑定的 TOTP 密钥迁入：加密落库、清掉待启用状态与恢复码并换安全戳。
    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        let sealed = self
            .totp_key
            .seal(user, secret)
            .ok_or(AccountError::Unavailable)?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let updated = user::Entity::update_many()
            .col_expr(user::Column::TotpSecret, Expr::val(sealed))
            .col_expr(user::Column::TotpPending, Expr::val(Option::<String>::None))
            .col_expr(user::Column::TotpPendingExpires, Expr::val(0_i64))
            .col_expr(user::Column::TotpLastStep, Expr::val(0_i64))
            .col_expr(user::Column::Stamp, Expr::val(stamp))
            .filter(user::Column::Id.eq(user))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        if updated.rows_affected != 1 {
            return Err(AccountError::Denied);
        }
        recovery_code::Entity::delete_many()
            .filter(recovery_code::Column::UserId.eq(user))
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }
}

impl AccountAdmin for SeaOrmAccountService {
    fn create_tenant<'a>(&'a self, id: &'a str, name: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(Self::create_tenant(self, id, name))
    }

    fn create_user<'a>(&'a self, account: NewAccount<'a>) -> AdminFuture<'a, i64> {
        Box::pin(Self::create_user(self, account))
    }

    fn find_user<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<i64>> {
        Box::pin(Self::find_user(self, username))
    }

    fn set_password<'a>(&'a self, user: i64, password: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(Self::set_password(self, user, password))
    }

    fn add_member<'a>(&'a self, user: i64, tenant: &'a str, role: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(Self::add_member(self, user, tenant, role))
    }

    fn remove_member<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(Self::remove_member(self, user, tenant))
    }

    fn role<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, Option<String>> {
        Box::pin(Self::role(self, user, tenant))
    }

    fn import_totp<'a>(&'a self, user: i64, secret: &'a [u8]) -> AdminFuture<'a, ()> {
        Box::pin(Self::import_totp(self, user, secret))
    }
}
