//! 不在 SeaORM 账户表里的内存账户 service：账户 id 是整数，实现注册与管理面的读写，自助注册与模拟登录只经 `AccountService` 与 `AccountAdmin` 契约用它。

use kxed_livecell::fly::account::*;
use kxed_livecell::Viewer;
use std::net::IpAddr;
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Roster(Mutex<Vec<Row>>);

#[derive(Clone)]
struct Row {
    id: i64,
    username: String,
    password: String,
    stamp: u64,
    disabled: bool,
}

const UNSUPPORTED: AccountError = AccountError::Unavailable;

impl Roster {
    fn insert(&self, account: NewAccount<'_>) -> Result<Row, AccountError> {
        if account.password.chars().count() < 12 {
            return Err(AccountError::PasswordRejected);
        }
        let mut rows = self.0.lock().unwrap();
        if rows.iter().any(|row| row.username == account.username) {
            return Err(AccountError::UsernameTaken);
        }
        let row = Row {
            id: rows.len() as i64 + 1,
            username: account.username.to_owned(),
            password: account.password.to_owned(),
            stamp: 1,
            disabled: false,
        };
        rows.push(row.clone());
        Ok(row)
    }

    fn row(&self, user: i64) -> Option<Row> {
        let rows = self.0.lock().unwrap();
        rows.iter().find(|row| row.id == user).cloned()
    }

    fn viewer_row(&self, viewer: &Viewer) -> Option<Row> {
        self.row(viewer.subject().and_then(account_id)?)
    }

    fn principal(row: &Row) -> AccountPrincipal {
        AccountPrincipal {
            subject: row.id.to_string(),
            security_stamp: row.stamp.to_string(),
        }
    }

    fn record(row: Row) -> AccountRecord {
        AccountRecord {
            id: row.id,
            display_name: row.username.clone(),
            identifier: row.username,
            identifiers: Vec::new(),
            disabled: row.disabled,
            totp_enabled: false,
        }
    }
}

impl AccountService for Roster {
    async fn login(
        &self,
        username: &str,
        password: &str,
        _: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        let rows = self.0.lock().unwrap();
        let found = rows
            .iter()
            .find(|row| row.username == username && row.password == password && !row.disabled);
        let row = found.ok_or(AccountError::InvalidCredentials)?;
        Ok(AccountLogin::Authenticated(Self::principal(row)))
    }
    async fn challenge(
        &self,
        _: &AccountPrincipal,
        _: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        Err(AccountError::InvalidCredentials)
    }
    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        let row = self.viewer_row(viewer);
        Ok(row.is_some_and(|row| !row.disabled && row.stamp.to_string() == stamp))
    }
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(true)
    }
    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        let row = self.viewer_row(viewer).ok_or(AccountError::Denied)?;
        Ok(AccountProfile::with_identifier(
            row.username.clone(),
            row.username,
            false,
        ))
    }
    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn change_password(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(Vec::new())
    }
    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::NotMember)
    }
    async fn begin_totp(&self, _: &Viewer, _: &str) -> Result<PendingTotp, AccountError> {
        Err(AccountError::Denied)
    }
    async fn confirm_totp(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn disable_totp(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn register(
        &self,
        account: NewAccount<'_>,
        _: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        Ok(Self::principal(&self.insert(account)?))
    }
    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }
}

impl AccountAdmin for Roster {
    async fn create_tenant(&self, _: &str, _: &str) -> Result<bool, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn provision_tenant(
        &self,
        _: &str,
        _: &str,
        _: i64,
        _: &str,
    ) -> Result<bool, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn find_tenant(&self, _: &str) -> Result<Option<AccountTenant>, AccountError> {
        Ok(None)
    }
    async fn list_tenants(
        &self,
        _: Option<&str>,
        _: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(Vec::new())
    }
    async fn list_tenants_page(
        &self,
        _: TenantListSort,
        _: u64,
        _: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        Ok((Vec::new(), 0))
    }
    async fn list_users_page(
        &self,
        _: Option<&str>,
        _: UserListSort,
        _: u64,
        _: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn list_members_in_tenant_page(
        &self,
        _: &str,
        _: MemberListSort,
        _: u64,
        _: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        Err(UNSUPPORTED)
    }
    fn min_password_chars(&self) -> usize {
        12
    }
    async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        Ok(self.insert(account)?.id)
    }
    async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        Ok(self
            .find_by_username(username)
            .await?
            .map(|record| record.id))
    }
    async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        let rows = self.0.lock().unwrap();
        let found = rows.iter().find(|row| row.username == username);
        Ok(found.cloned().map(Self::record))
    }
    async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        Ok(self.row(user).map(Self::record))
    }
    async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        let row = self.row(user).filter(|row| !row.disabled);
        Ok(row.map(|row| row.stamp.to_string()))
    }
    async fn list_users(&self, _: Option<i64>, _: u64) -> Result<Vec<AccountRecord>, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn list_users_by_prefix(
        &self,
        _: &str,
        _: Option<&str>,
        _: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn list_members_in_tenant(
        &self,
        _: &str,
        _: Option<i64>,
        _: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        let mut rows = self.0.lock().unwrap();
        let row = rows.iter_mut().find(|row| row.id == user);
        let row = row.ok_or(AccountError::NotFound)?;
        row.disabled = disabled;
        row.stamp += 1;
        Ok(())
    }
    async fn set_password(&self, _: i64, _: &str) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn delete_user(&self, _: i64) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn add_member_in_tenant(&self, _: i64, _: &str, _: &str) -> Result<bool, AccountError> {
        Err(UNSUPPORTED)
    }
    async fn update_member_in_tenant(&self, _: i64, _: &str, _: &str) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn remove_member_in_tenant(&self, _: i64, _: &str) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn find_role_in_tenant(&self, _: i64, _: &str) -> Result<Option<String>, AccountError> {
        Ok(None)
    }
    async fn import_totp(&self, _: i64, _: &[u8]) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn reset_totp(&self, _: i64) -> Result<(), AccountError> {
        Err(UNSUPPORTED)
    }
    async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        Err(UNSUPPORTED)
    }
}
