//! 管理面的写入：建租户与建账户；成员管理在 `members`，账户查询与停用在 `roster`，TOTP 的迁入与清除在 `enroll`，换密钥后的重新加密在 `rekey`。

use super::limits::{self, MAX_SOURCE_FAILURES};
use super::tables::{TenantCol, UserCol};
use super::username::normalized;
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountAdmin, AccountError, AccountPrincipal,
    AccountRecord, AccountTenant, MemberListSort, MemberRecord, NewAccount, TenantListSort,
    TotpRekey, UserListSort,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbErr, SqlErr};
use std::net::IpAddr;

/// 账户表只有用户名一个唯一键，冲突说明同名账户已存在；其余错误按存储不可用处理。
fn taken_or_unavailable(error: DbErr) -> AccountError {
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        AccountError::UsernameTaken
    } else {
        unavailable(error)
    }
}

impl SeaOrmAccountService {
    /// 返回是否新建：租户已存在时保留原名，返回 `false`，同时提交的两次只有一次得到 `true`。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(id) || !is_valid_account_name(name) {
            return Err(AccountError::InvalidName);
        }
        let mut insert = Query::insert();
        insert
            .into_table(self.tables.tenants_iden())
            .columns([TenantCol::Id, TenantCol::Name])
            .values_panic([id.into(), name.into()]);
        match self.db.execute(&insert).await {
            Ok(_) => Ok(true),
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                Ok(false)
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    /// 返回新账户的 SnowflakeId（`kxed_utils::id::next_id_i64()`）。
    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        Ok(self
            .insert_user(account, self.force_password_change_on_reset)
            .await?
            .0)
    }

    /// 自助注册：先占登录同一份来源额度 [`MAX_SOURCE_FAILURES`]，满额是 `RateLimited`，再按 `create_user` 开户，返回建立登录用的 principal。
    pub async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        limits::prune(&self.db, &self.tables)
            .await
            .map_err(unavailable)?;
        let bucket = limits::source_bucket(source);
        let admitted = limits::reserve(&self.db, &self.tables, &bucket, MAX_SOURCE_FAILURES).await;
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
        let stamp = new_stamp()?;
        let id = kxed_utils::id::next_id_i64();
        let mut insert = Query::insert();
        insert
            .into_table(self.tables.users_iden())
            .columns(UserCol::ALL)
            .values_panic([
                id.into(),
                username.into(),
                account.display_name.into(),
                hash.into(),
                stamp.clone().into(),
                false.into(),
                must_change_password.into(),
                0_i64.into(),
                0_i64.into(),
                Option::<String>::None.into(),
                Option::<String>::None.into(),
                0_i64.into(),
                0_i64.into(),
            ]);
        self.db
            .execute(&insert)
            .await
            .map_err(taken_or_unavailable)?;
        Ok((id, stamp))
    }

    /// 按规整后的用户名查找，全角半角、大小写与首尾空白不影响结果。
    pub async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        let query = Query::select()
            .column(UserCol::Id)
            .from(self.tables.users_iden())
            .and_where(Expr::col(UserCol::Username).eq(normalized(username)))
            .to_owned();
        let row = self.db.query_one(&query).await.map_err(unavailable)?;
        row.map(|row| row.try_get_by_index::<i64>(0))
            .transpose()
            .map_err(unavailable)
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

    async fn list_tenants_sorted(
        &self,
        sort: TenantListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        Self::list_tenants_sorted(self, sort, after, limit).await
    }

    async fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        Self::list_tenants_page(self, sort, offset, limit).await
    }

    async fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        Self::list_users_page(self, prefix, sort, offset, limit).await
    }

    async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        Self::list_members_in_tenant_page(self, tenant, sort, offset, limit).await
    }

    fn min_password_chars(&self) -> usize {
        self.passwords.min_chars()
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

    async fn list_users_sorted(
        &self,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Self::list_users_sorted(self, sort, after, limit).await
    }

    async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Self::list_users_by_prefix(self, prefix, after, limit).await
    }

    async fn list_users_by_prefix_sorted(
        &self,
        prefix: &str,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Self::list_users_by_prefix_sorted(self, prefix, sort, after, limit).await
    }

    async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        Self::list_members_in_tenant(self, tenant, after, limit).await
    }

    async fn list_members_in_tenant_sorted(
        &self,
        tenant: &str,
        sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        Self::list_members_in_tenant_sorted(self, tenant, sort, after, limit).await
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
    ) -> Result<(), AccountError> {
        Self::update_member_in_tenant(self, user, tenant, role).await
    }

    async fn remove_member_in_tenant(&self, user: i64, tenant: &str) -> Result<(), AccountError> {
        Self::remove_member_in_tenant(self, user, tenant).await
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
