//! Fly 账户写入与审计。应用在调用前完成授权。

mod audit;
mod members;
mod names;

pub(super) use names::{check_names, check_tenant_id, unknown_user};

use super::FlyAccounts;
use super::account_error::{PASSWORD_TOO_SHORT_CODE, TENANT_NOT_FOUND_CODE, account_error_of};
use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell::fly::account::{
    AccountAdminRef, AccountError, AccountLifecycleEvent, AccountRecord, AccountTenant, FlyActor,
    NewAccount, TotpRekey,
};

#[cfg(feature = "livecell-fly-seaorm")]
pub(super) const SERVICE_MISMATCH_CODE: &str = "fly_account_service_mismatch";
pub(super) const ADMIN_UNSUPPORTED_CODE: &str = "fly_admin_unsupported";

/// 账户服务的管理接口。应用须先对当前操作和目标资源授权。
/// 通过 `admin_for(actor)` 绑定的账户 ID 用于写入审计日志。
#[derive(Clone, Copy)]
pub struct FlyAdmin<'a> {
    admin: AccountAdminRef<'a>,
    accounts: Option<&'a FlyAccounts>,
    source: &'static str,
    actor: Option<FlyActor>,
}

/// 直接持有 `AccountService` 时的入口。
impl<'a> From<AccountAdminRef<'a>> for FlyAdmin<'a> {
    fn from(admin: AccountAdminRef<'a>) -> Self {
        Self {
            admin,
            accounts: None,
            source: audit::HANDLER,
            actor: None,
        }
    }
}

impl<'a> FlyAdmin<'a> {
    pub(super) fn registered(admin: AccountAdminRef<'a>, accounts: &'a FlyAccounts) -> Self {
        Self {
            accounts: Some(accounts),
            ..Self::from(admin)
        }
    }

    /// 审计日志的 `source` 记为 `command`。
    pub(super) fn in_command(self) -> Self {
        Self {
            source: audit::COMMAND,
            ..self
        }
    }

    /// `FlyAccounts::admin_for` 的调用者：审计日志的 `actor` 记为他。
    pub(in crate::livecell::fly) fn acting(self, actor: FlyActor) -> Self {
        Self {
            actor: Some(actor),
            ..self
        }
    }
}

impl FlyAdmin<'_> {
    /// 密码被拒时写出最短长度，运维不必去查所用 service 的规则。
    pub(super) fn failure(&self, error: AccountError) -> AppErr {
        match error {
            AccountError::PasswordRejected => AppErr::unprocessable(format!(
                "the password must have at least {} characters",
                self.min_password_chars()
            ))
            .with_code(PASSWORD_TOO_SHORT_CODE),
            other => account_error_of(other),
        }
    }

    pub fn min_password_chars(&self) -> usize {
        self.admin.min_password_chars()
    }

    /// 返回是否新建了租户：已存在时保留原名、返回 `false`、不写日志，同时提交的两次只有一次得到 `true`；要知道生效的名字用 [`Self::require_tenant`] 回读。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AppErr> {
        let created = self.admin.create_tenant(id, name).await;
        let created = created.map_err(|error| self.failure(error))?;
        if created {
            crate::auth::invalidate_turn_auth_caches();
            self.record("tenant.create", None, Some(id), None);
        }
        Ok(created)
    }

    pub async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AppErr> {
        let found = self.admin.find_tenant(id).await;
        found.map_err(|error| self.failure(error))
    }

    /// 租户不存在是带 code `fly_tenant_not_found` 的 404：成员表不校验租户，写错的 id 会留下一条日后生效的成员关系。
    pub async fn require_tenant(&self, id: &str) -> Result<AccountTenant, AppErr> {
        self.find_tenant(id).await?.ok_or_else(|| {
            AppErr::new(StatusCode::NOT_FOUND, format!("tenant {id} does not exist"))
                .with_code(TENANT_NOT_FOUND_CODE)
        })
    }

    /// 返回新账户的 id，它就是认证记录的 subject。
    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AppErr> {
        let created = self.admin.create_user(account).await;
        let user = created.map_err(|error| self.failure(error))?;
        crate::auth::invalidate_turn_auth_caches();
        self.record("user.create", Some(user), None, None);
        Ok(user)
    }

    /// 用户名对应的账户 id，账户不存在时为 `None`。
    pub async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AppErr> {
        let found = self.admin.find_user_id(username).await;
        found.map_err(|error| self.failure(error))
    }

    /// 用户名对应的账户 id，账户不存在是 404。
    pub async fn require_user_id(&self, username: &str) -> Result<i64, AppErr> {
        self.find_user_id(username)
            .await?
            .ok_or_else(|| unknown_user(username))
    }

    pub async fn find_by_username(&self, username: &str) -> Result<Option<AccountRecord>, AppErr> {
        let found = self.admin.find_by_username(username).await;
        found.map_err(|error| self.failure(error))
    }

    /// 按账户 id 读，不经用户名规整，见 `AccountAdmin::find_by_id`。
    pub async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AppErr> {
        let found = self.admin.find_by_id(user).await;
        found.map_err(|error| self.failure(error))
    }

    /// 账户当前的安全戳，停用或不存在时为 `None`，见 `AccountAdmin::find_security_stamp`。
    pub async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AppErr> {
        let found = self.admin.find_security_stamp(user).await;
        found.map_err(|error| self.failure(error))
    }

    /// 按 id 升序列出 id 大于 `after` 的账户，至多 `limit` 个。
    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AppErr> {
        let listed = self.admin.list_users(after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    /// 只列规整后的用户名以 `prefix` 开头的账户，按用户名升序，下一页把上一页最后一个用户名传回 `after`。
    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AppErr> {
        let listed = self.admin.list_users_by_prefix(prefix, after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    pub(super) async fn emit(&self, event: AccountLifecycleEvent) {
        if let Some(accounts) = self.accounts {
            accounts.emit_lifecycle(event).await;
        }
    }
    async fn check_not_protected(&self, user: i64) -> Result<(), AppErr> {
        match self.accounts {
            Some(accounts) => accounts
                .check_not_protected(user)
                .await
                .map_err(|e| self.failure(e)),
            None => Ok(()),
        }
    }

    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AppErr> {
        if disabled {
            self.check_not_protected(user).await?;
        }
        self.admin
            .set_disabled(user, disabled)
            .await
            .map_err(|e| self.failure(e))?;
        crate::auth::invalidate_turn_auth_caches();
        let (action, event) = if disabled {
            (
                "user.disable",
                AccountLifecycleEvent::UserDisabled { user_id: user },
            )
        } else {
            (
                "user.enable",
                AccountLifecycleEvent::UserEnabled { user_id: user },
            )
        };
        self.emit(event).await;
        self.record(action, Some(user), None, None);
        Ok(())
    }

    pub async fn set_password(&self, user: i64, password: SecretString) -> Result<(), AppErr> {
        self.admin
            .set_password(user, password.expose_secret())
            .await
            .map_err(|e| self.failure(e))?;
        crate::auth::invalidate_turn_auth_caches();
        self.emit(AccountLifecycleEvent::PasswordChanged { user_id: user })
            .await;
        self.record("user.password", Some(user), None, None);
        Ok(())
    }

    /// 删除账户连同成员关系与两步验证，见 `AccountAdmin::delete_user`；账户不存在是 404，业务表经外键引用它时是 409 `account_referenced`。
    pub async fn delete_user(&self, user: i64) -> Result<(), AppErr> {
        self.check_not_protected(user).await?;
        self.admin
            .delete_user(user)
            .await
            .map_err(|e| self.failure(e))?;
        crate::auth::invalidate_turn_auth_caches();
        self.emit(AccountLifecycleEvent::UserDeleted { user_id: user })
            .await;
        self.record("user.delete", Some(user), None, None);
        Ok(())
    }

    /// 在应用自己的事务里删账户，与业务行的删除一起提交或回滚，见 `FlyIdentityService::delete_user_within`：事务开在账户表以外的库上是 500 `account_transaction_database_mismatch`，其余错误同 [`Self::delete_user`]；不撤销认证记录，也不写日志（这里还不知道事务是否提交）。
    /// 账户 service 不是 SeaORM 驱动的 [`super::FlyIdentityService`] 是应用接线错误，500 `fly_account_service_mismatch`。
    #[cfg(feature = "livecell-fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
    pub async fn delete_user_within(
        &self,
        txn: &crate::seaorm::sea_orm::DatabaseTransaction,
        user: i64,
    ) -> Result<(), AppErr> {
        let Some(service) = self
            .admin
            .downcast_ref::<super::identity_service::FlyIdentityService>()
        else {
            return Err(AppErr::wiring(
                "delete_user_within needs FlyIdentityService; the AccountService in use keeps its accounts elsewhere",
            )
            .with_code(SERVICE_MISMATCH_CODE));
        };
        let deleted = service.delete_user_within(txn, user).await;
        deleted.map_err(|error| self.failure(error))
    }

    /// 开通租户：建租户与它的第一个成员在一个事务里提交，返回是否建成；租户已存在时为 `false`，什么都不改，账户已不存在时是 404。
    /// 应用指定首位成员角色，成功时记录 `tenant.provision`。
    pub async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AppErr> {
        let created = self.admin.provision_tenant(id, name, user, role).await;
        let created = created.map_err(|error| self.failure(error))?;
        if created {
            crate::auth::invalidate_turn_auth_caches();
            self.record("tenant.provision", Some(user), Some(id), Some(role));
        }
        Ok(created)
    }

    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AppErr> {
        let imported = self.admin.import_totp(user, secret).await;
        imported.map_err(|error| self.failure(error))?;
        crate::auth::invalidate_turn_auth_caches();
        self.record("totp.import", Some(user), None, None);
        Ok(())
    }

    pub async fn reset_totp(&self, user: i64) -> Result<(), AppErr> {
        let reset = self.admin.reset_totp(user).await;
        reset.map_err(|error| self.failure(error))?;
        crate::auth::invalidate_turn_auth_caches();
        self.emit(AccountLifecycleEvent::TotpReset { user_id: user })
            .await;
        self.record("totp.reset", Some(user), None, None);
        Ok(())
    }

    /// 轮换 TOTP 加密密钥后把待轮换密钥加密的密文按当前密钥重新加密，见 `AccountAdmin::rekey_totp`。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AppErr> {
        let rekeyed = self.admin.rekey_totp().await;
        rekeyed.map_err(|error| self.failure(error))
    }
}
