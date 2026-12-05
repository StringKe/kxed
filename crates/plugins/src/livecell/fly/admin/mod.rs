//! 命令与 handler 用的账户管理面：`FlyAccounts::admin()` 与 `admin_for(actor)` 返回 [`FlyAdmin`]，它的失败已经是带状态码的 `AppErr`，转换表在 `account_error`；成员写入前的判定在 `roles`，审计日志在 `audit`，命令的名字检查在 `names`。

mod audit;
mod names;
mod roles;

pub(super) use names::{check_names, check_tenant_id, unknown_user};

use super::account_error::{account_error_of, PASSWORD_TOO_SHORT_CODE, TENANT_NOT_FOUND_CODE};
use super::FlyAccounts;
use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell::fly::account::{
    AccountAdminRef, AccountError, AccountLifecycleEvent, AccountRecord, AccountTenant, FlyActor,
    ManagerGuard, MemberRecord, NewAccount, TotpRekey,
};

#[cfg(feature = "livecell-fly-seaorm")]
pub(super) const SERVICE_MISMATCH_CODE: &str = "fly_account_service_mismatch";
pub(super) const ADMIN_UNSUPPORTED_CODE: &str = "fly_admin_unsupported";

/// 账户 service 的管理面，方法与 `AccountAdmin` 同名，命令与 handler 里直接 `?`；授予或改变访问的写入成功后写一条 `kxed::livecell::admin` 日志。经 `admin_for(actor)` 取得时成员写入按调用者的上限判定，其余写入要调用者是运维。
/// 目标账户不存在是 404，不是租户成员是带 code `fly_member_not_found` 的 404，`Denied` 与越权是 403 `fly_account_denied`，用户名占用、删除时仍被外键引用与保不住最后一个管理员是 409，密码与名字不合规、`InvalidCredentials` 与不是登记角色的 `role`（code `fly_invalid_role`）是 422，限流是 429，存储不可用是 503（命令以 69 退出）；全表见 plugins/livecell/fly/docs/FLY.md 的「AccountError 的出口」。
#[derive(Clone, Copy)]
pub struct FlyAdmin<'a> {
    admin: AccountAdminRef<'a>,
    accounts: Option<&'a FlyAccounts>,
    source: &'static str,
    actor: Option<FlyActor>,
    manager_guard: Option<ManagerGuard<'a>>,
}

/// 直接持有 `AccountService` 时的入口：没有 `FlyAccounts` 的登记，角色不核对，改角色与移出前要先 [`FlyAdmin::with_manager_guard`]。
impl<'a> From<AccountAdminRef<'a>> for FlyAdmin<'a> {
    fn from(admin: AccountAdminRef<'a>) -> Self {
        Self {
            admin,
            accounts: None,
            source: audit::HANDLER,
            actor: None,
            manager_guard: None,
        }
    }
}

impl<'a> FlyAdmin<'a> {
    /// 读 `accounts` 上 `with_roles` 与 `with_operators` 的登记，与 `fly member` 命令同一份。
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

    /// `FlyAccounts::admin_for` 的调用者：审计日志的 `actor` 记为他，成员写入按他的上限判定。
    pub(in crate::livecell::fly) fn acting(self, actor: FlyActor) -> Self {
        Self {
            actor: Some(actor),
            ..self
        }
    }

    /// 改角色与移出不用登记的管理员角色，改用 `manager_guard`：命令的 `--manager-role` 与 `--allow-no-manager`、有意清空管理员的 `ManagerGuard::ALLOW_NONE`；经 `admin_for` 取得时调用者的上限照样判定。
    pub fn with_manager_guard<'g>(self, manager_guard: ManagerGuard<'g>) -> FlyAdmin<'g>
    where
        'a: 'g,
    {
        FlyAdmin {
            admin: self.admin,
            accounts: self.accounts,
            source: self.source,
            actor: self.actor,
            manager_guard: Some(manager_guard),
        }
    }
}

impl FlyAdmin<'_> {
    /// 密码被拒时写出最短长度，运维不必去查所用 service 的规则。
    fn failure(&self, error: AccountError) -> AppErr {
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
        self.check_operator().await?;
        let created = self.admin.create_tenant(id, name).await;
        let created = created.map_err(|error| self.failure(error))?;
        if created {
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
        self.check_operator().await?;
        let created = self.admin.create_user(account).await;
        let user = created.map_err(|error| self.failure(error))?;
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

    /// 按账户 id 升序列出租户的成员与角色，至多 `limit` 个；租户不存在时是空表，要报 404 先调 [`Self::require_tenant`]。
    pub async fn list_members(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AppErr> {
        let listed = self.admin.list_members(tenant, after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    async fn emit(&self, event: AccountLifecycleEvent) {
        if let Some(accounts) = self.accounts { accounts.emit_lifecycle(event).await; }
    }
    async fn check_not_protected(&self, user: i64) -> Result<(), AppErr> {
        match self.accounts {
            Some(accounts) => accounts.check_not_protected(user).await.map_err(|e| self.failure(e)),
            None => Ok(()),
        }
    }

    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AppErr> {
        self.check_operator().await?;
        if disabled {
            self.check_not_protected(user).await?;
        }
        self.admin.set_disabled(user, disabled).await.map_err(|e| self.failure(e))?;
        let (action, event) = if disabled {
            ("user.disable", AccountLifecycleEvent::UserDisabled { user_id: user })
        } else {
            ("user.enable", AccountLifecycleEvent::UserEnabled { user_id: user })
        };
        self.emit(event).await;
        self.record(action, Some(user), None, None);
        Ok(())
    }

    pub async fn set_password(&self, user: i64, password: SecretString) -> Result<(), AppErr> {
        self.check_operator().await?;
        self.admin.set_password(user, password.expose_secret()).await.map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::PasswordChanged { user_id: user }).await;
        self.record("user.password", Some(user), None, None);
        Ok(())
    }

    /// 删除账户连同成员关系与两步验证，见 `AccountAdmin::delete_user`；账户不存在是 404，业务表经外键引用它时是 409 `account_referenced`。
    pub async fn delete_user(&self, user: i64) -> Result<(), AppErr> {
        self.check_operator().await?;
        self.check_not_protected(user).await?;
        self.admin.delete_user(user).await.map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::UserDeleted { user_id: user }).await;
        self.record("user.delete", Some(user), None, None);
        Ok(())
    }

    /// 在应用自己的事务里删账户，与业务行的删除一起提交或回滚，见 `SeaOrmAccountService::delete_user_within`：事务开在账户表以外的库上是 500 `account_transaction_database_mismatch`，其余错误同 [`Self::delete_user`]；不撤销认证记录，也不写日志（这里还不知道事务是否提交）。
    /// 账户 service 不是 `SeaOrmAccountService` 是应用接线错误，500 `fly_account_service_mismatch`。
    #[cfg(feature = "livecell-fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
    pub async fn delete_user_within(
        &self,
        txn: &crate::seaorm::sea_orm::DatabaseTransaction,
        user: i64,
    ) -> Result<(), AppErr> {
        use kxed_livecell::fly::seaorm::SeaOrmAccountService;
        let Some(service) = self.admin.downcast_ref::<SeaOrmAccountService>() else {
            return Err(AppErr::wiring(
                "delete_user_within needs SeaOrmAccountService; the AccountService in use keeps its accounts elsewhere",
            )
            .with_code(SERVICE_MISMATCH_CODE));
        };
        self.check_operator().await?;
        let deleted = service.delete_user_within(txn, user).await;
        deleted.map_err(|error| self.failure(error))
    }

    /// 返回是否新加了成员关系：已存在时保留原角色并返回 `false`；用 [`Self::find_role`] 回读生效的角色，改角色用 [`Self::update_member`]。
    /// 登记了 `with_roles` 时 `role` 要是登记的角色（运维租户另收运维角色），否则什么都不写，返回 422 `fly_invalid_role`；经 `admin_for(actor)` 取得时调用者此刻要是这个租户的管理员，`role` 不高于他的角色，运维角色只有运维能授予，否则是 403。
    pub async fn add_member(&self, user: i64, tenant: &str, role: &str) -> Result<bool, AppErr> {
        self.check_role(tenant, role)?;
        self.check_grant(tenant, role).await?;
        let added = self.admin.add_member(user, tenant, role).await;
        let added = added.map_err(|error| self.failure(error))?;
        if added {
            self.record("member.add", Some(user), Some(tenant), Some(role));
        }
        Ok(added)
    }

    /// 改成员角色，见 `AccountAdmin::update_member`；`role` 的核对同 [`Self::add_member`]。缺省保住 `with_roles` 登记的管理员角色（[`Self::with_manager_guard`] 换一份），经 `admin_for(actor)` 取得时另按内置成员页的上限在写入的事务里判定，改成、改走或移出运维角色要调用者本身是运维，越权是 403。
    /// 改动会让租户里不再有管理员时什么都不改，返回带 code `fly_last_manager_conflict` 的 409；不是成员是带 code `fly_member_not_found` 的 404。
    pub async fn update_member(&self, user: i64, tenant: &str, role: &str) -> Result<(), AppErr> {
        self.check_role(tenant, role)?;
        let guard = self.member_guard(tenant)?;
        self.admin.update_member(user, tenant, role, guard).await.map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::MemberRoleChanged { user_id: user, tenant_id: tenant.to_owned(), role: role.to_owned() }).await;
        self.record("member.update", Some(user), Some(tenant), Some(role));
        Ok(())
    }

    /// 移出租户，见 `AccountAdmin::remove_member`；守卫与失败同 [`Self::update_member`]。
    pub async fn remove_member(&self, user: i64, tenant: &str) -> Result<(), AppErr> {
        let guard = self.member_guard(tenant)?;
        self.admin.remove_member(user, tenant, guard).await.map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::MemberRemoved { user_id: user, tenant_id: tenant.to_owned() }).await;
        self.record("member.remove", Some(user), Some(tenant), None);
        Ok(())
    }

    /// 开通租户：建租户与它的第一个成员在一个事务里提交，返回是否建成；租户已存在时为 `false`，什么都不改，账户已不存在时是 404。
    /// `role` 的核对同 [`Self::add_member`]，审计动作是 `tenant.provision`；经 `admin_for(actor)` 取得时调用者要是 `with_operators` 登记的运维，否则是 403。
    pub async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AppErr> {
        self.check_role(id, role)?;
        self.check_operator().await?;
        let created = self.admin.provision_tenant(id, name, user, role).await;
        let created = created.map_err(|error| self.failure(error))?;
        if created {
            self.record("tenant.provision", Some(user), Some(id), Some(role));
        }
        Ok(created)
    }

    pub async fn find_role(&self, user: i64, tenant: &str) -> Result<Option<String>, AppErr> {
        let found = self.admin.find_role(user, tenant).await;
        found.map_err(|error| self.failure(error))
    }

    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AppErr> {
        self.check_operator().await?;
        let imported = self.admin.import_totp(user, secret).await;
        imported.map_err(|error| self.failure(error))?;
        self.record("totp.import", Some(user), None, None);
        Ok(())
    }

    pub async fn reset_totp(&self, user: i64) -> Result<(), AppErr> {
        self.check_operator().await?;
        let reset = self.admin.reset_totp(user).await;
        reset.map_err(|error| self.failure(error))?;
        self.emit(AccountLifecycleEvent::TotpReset { user_id: user })
            .await;
        self.record("totp.reset", Some(user), None, None);
        Ok(())
    }

    /// 轮换 TOTP 加密密钥后把待轮换密钥加密的密文按当前密钥重新加密，见 `AccountAdmin::rekey_totp`。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AppErr> {
        self.check_operator().await?;
        let rekeyed = self.admin.rekey_totp().await;
        rekeyed.map_err(|error| self.failure(error))
    }
}
