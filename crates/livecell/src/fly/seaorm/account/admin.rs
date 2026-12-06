//! 建表与管理面的写入：建租户与建账户；成员管理在 `members`，账户查询与停用在 `roster`，TOTP 的迁入与清除在 `enroll`，换密钥后的重新加密在 `rekey`。
//! 登录页之外的账户来源（初始化、从外部系统迁移、后台开户）都经管理面写入，密码哈希与密钥加密和登录路径用同一套实现。

use super::limits::{self, MAX_SOURCE_FAILURES};
use super::password::MIN_PASSWORD_CHARS;
use super::tables::{login_limit, membership, recovery_code, tenant, user};
use super::username::normalized;
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountAdmin, AccountError, AccountPrincipal,
    AccountRecord, AccountTenant, ManagerGuard, MemberRecord, NewAccount, TotpRekey,
};
use sea_orm::sea_query::Table;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, DbErr, EntityTrait, QueryFilter, Schema, Set, SqlErr,
};
use std::net::IpAddr;

/// MySQL 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其他后端单独建索引。
/// MySQL 与 TiDB 上表建成 `utf8mb4_bin`：用户名只按规整后的字节比较，缺省排序规则会让重音变体命中别人的账户。
async fn create<E: EntityTrait, C: ConnectionTrait>(db: &C, entity: E) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    let mut table = schema.create_table_from_entity(entity);
    table.if_not_exists();
    let mut indexes = schema.create_index_from_entity(entity);
    if backend == DbBackend::MySql {
        table
            .engine("InnoDB")
            .character_set("utf8mb4")
            .collate("utf8mb4_bin");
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

async fn discard<E: EntityTrait, C: ConnectionTrait>(db: &C, entity: E) -> Result<(), DbErr> {
    let mut table = Table::drop();
    table.table(entity).if_exists();
    db.execute(&table).await.map(drop)
}

/// 账户表只有用户名一个唯一键，冲突说明同名账户已存在；其余错误按存储不可用处理。
fn taken_or_unavailable(error: DbErr) -> AccountError {
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        AccountError::UsernameTaken
    } else {
        unavailable(error)
    }
}

impl SeaOrmAccountService {
    /// 已存在的表与索引保持不动。PostgreSQL 上并发 `CREATE TABLE IF NOT EXISTS` 同一张表会撞唯一约束，应用经 [`SeaOrmAccountService::migrations`] 在迁移锁下执行。
    pub(crate) async fn create_tables<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
        create(db, tenant::Entity).await?;
        create(db, user::Entity).await?;
        create(db, membership::Entity).await?;
        create(db, login_limit::Entity).await?;
        create(db, recovery_code::Entity).await
    }

    /// 按建表的逆序删除五张表；已不存在的表跳过，回滚到一半重跑时不会卡在删过的表上。
    pub(crate) async fn drop_tables<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
        discard(db, recovery_code::Entity).await?;
        discard(db, login_limit::Entity).await?;
        discard(db, membership::Entity).await?;
        discard(db, user::Entity).await?;
        discard(db, tenant::Entity).await
    }

    /// 返回是否新建：租户已存在时保留原名，返回 `false`，同时提交的两次只有一次得到 `true`。
    /// id 不合 [`is_valid_tenant_id`] 或名字不合 [`is_valid_account_name`] 返回 `InvalidName`。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(id) || !is_valid_account_name(name) {
            return Err(AccountError::InvalidName);
        }
        let row = tenant::ActiveModel {
            id: Set(id.to_owned()),
            name: Set(name.to_owned()),
        };
        // 按主键冲突判定是否已存在：MySQL 驱动报告匹配行数，`ON DUPLICATE KEY` 的写法分不出新建与已存在。
        match tenant::Entity::insert(row)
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

    /// 返回新账户的 id，它就是 `Viewer::subject`。`password` 至少 `MIN_PASSWORD_CHARS` 个字符，否则返回 `PasswordRejected`；
    /// 用户名先 NFKC、转小写、去首尾空白再存，规整后已被占用返回 `UsernameTaken`，用户名或显示名不合 [`is_valid_account_name`] 返回 `InvalidName`。
    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        Ok(self
            .insert_user(account, self.force_password_change_on_reset)
            .await?
            .0)
    }

    /// 自助注册：先占登录同一份来源额度 [`MAX_SOURCE_FAILURES`]，满额是 `RateLimited`，再按 `create_user` 开户，返回建立登录用的 principal。
    /// 成功与失败都不退这一次：用户名被占用的 409 也计数，同一来源探测用户名与批量开户都受这一份上限约束。
    pub async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        limits::prune(&self.db).await.map_err(unavailable)?;
        let bucket = limits::source_bucket(source);
        let admitted = limits::reserve(&self.db, &bucket, MAX_SOURCE_FAILURES).await;
        if !admitted.map_err(unavailable)? {
            return Err(AccountError::RateLimited);
        }
        let (id, stamp) = self.insert_user(account, false).await?;
        Ok(AccountPrincipal {
            subject: id.to_string(),
            security_stamp: stamp,
        })
    }

    async fn insert_user(
        &self,
        account: NewAccount<'_>,
        must_change_password: bool,
    ) -> Result<(i64, String), AccountError> {
        let username = normalized(account.username);
        if !is_valid_account_name(&username) || !is_valid_account_name(account.display_name) {
            return Err(AccountError::InvalidName);
        }
        let hash = self.passwords.hash(account.password).await?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let row = user::ActiveModel {
            username: Set(username),
            display_name: Set(account.display_name.to_owned()),
            password_hash: Set(hash),
            stamp: Set(stamp.clone()),
            disabled: Set(false),
            must_change_password: Set(must_change_password),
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
            .map_err(taken_or_unavailable)?;
        Ok((inserted.last_insert_id, stamp))
    }

    /// 按规整后的用户名查找，全角半角、大小写与首尾空白不影响结果。
    pub async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(normalized(username)))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(|row| row.id))
    }
}

impl AccountAdmin for SeaOrmAccountService {
    async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        Self::create_tenant(self, id, name).await
    }

    async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        Self::provision_tenant(self, id, name, user, role).await
    }

    async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        Self::find_tenant(self, id).await
    }

    async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        Self::list_tenants(self, after, limit).await
    }

    fn min_password_chars(&self) -> usize {
        MIN_PASSWORD_CHARS
    }

    async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        Self::create_user(self, account).await
    }

    async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        Self::find_user_id(self, username).await
    }

    async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        Self::find_by_username(self, username).await
    }

    async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        Self::find_by_id(self, user).await
    }

    async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        Self::find_security_stamp(self, user).await
    }

    async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Self::list_users(self, after, limit).await
    }

    async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Self::list_users_by_prefix(self, prefix, after, limit).await
    }

    async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        Self::list_members_in_tenant(self, tenant, after, limit).await
    }

    async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        Self::set_disabled(self, user, disabled).await
    }

    async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        Self::set_password(self, user, password).await
    }

    async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        Self::delete_user(self, user).await
    }

    async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        Self::add_member_in_tenant(self, user, tenant, role).await
    }

    async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        Self::update_member_in_tenant(self, user, tenant, role, manager_guard).await
    }

    async fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        Self::remove_member_in_tenant(self, user, tenant, manager_guard).await
    }

    async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        Self::find_role_in_tenant(self, user, tenant).await
    }

    async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        Self::import_totp(self, user, secret).await
    }

    async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        Self::reset_totp(self, user).await
    }

    async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        Self::rekey_totp(self).await
    }
}
