//! 全站用户管理页：列表、按用户名开头搜索、开户、开通租户、停用与启用、重置密码、清除两步验证和删除。这些操作对账户所在的全部租户都生效，所以只对运维租户里持有运维角色的调用者开放，租户管理员管自己的成员用 [`super::MembersResource`]。

mod contract;
mod impersonation;
mod presentation;
mod provision;

use super::recent::Recent;
use super::roles::{Operators, OperatorsError, TenantRoles};
use super::{denied, input_failure, write_failure, Accounts, Read};
use crate::fly::account::{
    AccountError, AccountLifecycleEvent, AccountLifecycleSink, AccountRecord, SharedAccountService,
};
use crate::fly::ResourceError;
use crate::sdui::{cell_text, ComponentFuture, Viewer};
use presentation::{DELETE, DISABLE, ENABLE, RESET_PASSWORD, RESET_TWO_FACTOR};
use serde_json::Value;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

type Revoker = Arc<dyn Fn(i64) -> ComponentFuture<'static, ()> + Send + Sync>;

const SOURCE: &str = "users_page";

/// 搜索时按用户名翻页，游标是这一页最后一个用户名。
fn username_cursor(_: i64, row: &Value) -> String {
    cell_text(row.get("username"))
}

/// `R` 是应用的租户角色：「开通租户」把指定账户设为新租户里 `R` 的第一个管理员角色。
/// service、guard、撤销与开放范围用 `FlyAccounts::users_resource` 给出的那一份。
pub struct UsersResource<R> {
    accounts: Accounts,
    operators: Arc<Operators>,
    rows: Recent<i64, Option<AccountRecord>>,
    revoke: Revoker,
    lifecycle: Option<AccountLifecycleSink>,
    protected_usernames: Arc<[String]>,
    impersonate: Option<Arc<str>>,
    single_tenant: bool,
    roles: PhantomData<fn() -> R>,
}

impl<R> Clone for UsersResource<R> {
    fn clone(&self) -> Self {
        Self {
            accounts: self.accounts.clone(),
            operators: self.operators.clone(),
            rows: self.rows.clone(),
            revoke: self.revoke.clone(),
            lifecycle: self.lifecycle.clone(),
            protected_usernames: self.protected_usernames.clone(),
            impersonate: self.impersonate.clone(),
            single_tenant: self.single_tenant,
            roles: PhantomData,
        }
    }
}

impl<R: TenantRoles> UsersResource<R> {
    /// 调用者当前所在的租户是 `operators.tenant`、且在其中的角色属于 `operators.roles` 时才能打开这一页，其他人在导航里看不到它。
    /// 删除提交之后调用 `revoke_sessions(user)` 立即撤销这个账户的全部认证记录，与 `fly user delete` 相同；撤销是必传参数，两条构造路径删除后的结局一样。
    /// `operators` 不能用时返回 [`OperatorsError`]，页面不会建成一个对谁都隐藏或可被租户管理员授予的样子。
    pub fn new<F>(
        service: SharedAccountService,
        guard: impl AsRef<str>,
        operators: Operators,
        revoke_sessions: impl Fn(i64) -> F + Send + Sync + 'static,
    ) -> Result<Self, OperatorsError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Ok(Self {
            accounts: Accounts::new(service, guard.as_ref()),
            operators: operators.shared::<R>()?,
            rows: Recent::default(),
            revoke: Arc::new(move |user| -> ComponentFuture<'static, ()> {
                Box::pin(revoke_sessions(user))
            }),
            lifecycle: None,
            protected_usernames: Arc::from([]),
            impersonate: None,
            single_tenant: false,
            roles: PhantomData,
        })
    }

    /// 单租户模式：隐藏并禁止「开通租户」（`provision_tenant`）动作（含服务端执行拦截）。
    #[must_use]
    pub fn with_single_tenant(mut self, single_tenant: bool) -> Self {
        self.single_tenant = single_tenant;
        self
    }

    /// 绑定账户生命周期钩子（停用/启用/改密/重置 TOTP/删除提交成功后统一触发）。
    pub fn with_lifecycle(mut self, sink: AccountLifecycleSink) -> Self {
        self.lifecycle = Some(sink);
        self
    }

    /// 配置受保护的种子超管用户名列表，禁止在用户管理页对其进行停用或删除。
    pub fn with_protected_usernames(
        mut self,
        usernames: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let names: Vec<String> = usernames
            .into_iter()
            .map(|u| u.into().trim().to_ascii_lowercase())
            .filter(|u| !u.is_empty())
            .collect();
        self.protected_usernames = Arc::from(names);
        self
    }

    fn is_protected(&self, username: &str) -> bool {
        let lower = username.trim().to_ascii_lowercase();
        self.protected_usernames.iter().any(|p| p == &lower)
    }

    async fn emit(&self, event: AccountLifecycleEvent) {
        if let Some(sink) = &self.lifecycle {
            sink(event).await;
        }
    }

    /// 返回调用者的账户 id；角色被撤销后，最迟在近期读数过期后页面隐藏，写入则立即被拒。
    async fn operator(&self, viewer: &Viewer, read: Read) -> Result<Option<i64>, ResourceError> {
        let tenant = self.operators.tenant.as_str();
        let in_tenant = viewer.tenant() == Some(tenant);
        let Some(actor) = self.accounts.actor(viewer).filter(|_| in_tenant) else {
            return Ok(None);
        };
        let role = self.accounts.find_role(actor, tenant, read).await?;
        let is_operator = role.is_some_and(|role| self.operators.roles.contains(&role));
        Ok(is_operator.then_some(actor))
    }

    async fn require_operator(&self, viewer: &Viewer, read: Read) -> Result<i64, ResourceError> {
        self.operator(viewer, read).await?.ok_or_else(denied)
    }

    async fn account(&self, id: i64, read: Read) -> Result<AccountRecord, ResourceError> {
        let recent = match read {
            Read::Recent => self.rows.get(&id),
            Read::Fresh => None,
        };
        let found = match recent {
            Some(found) => found,
            None => {
                let found = self.accounts.admin()?.find_by_id(id).await?;
                self.rows.put(id, found.clone());
                found
            }
        };
        found.ok_or_else(|| AccountError::NotFound.into())
    }

    /// 停用只给启用中的账户，启用只给停用的账户，清除两步验证只给启用了它的账户；调用者自己的账户在个人账户页改，这里不给任何动作。
    async fn allows(
        &self,
        actor: i64,
        action: &str,
        id: i64,
        read: Read,
    ) -> Result<bool, ResourceError> {
        if id == actor {
            return Ok(false);
        }
        let account = self.account(id, read).await?;
        let protected = self.is_protected(&account.username);
        Ok(match action {
            DISABLE => !account.disabled && !protected,
            ENABLE => account.disabled,
            RESET_TWO_FACTOR => account.totp_enabled,
            RESET_PASSWORD => true,
            DELETE => !protected,
            _ => false,
        })
    }

    /// 返回审计事件的动作名，见 `admin_log`。
    async fn apply(
        &self,
        action: &str,
        id: i64,
        data: &Value,
    ) -> Result<&'static str, ResourceError> {
        let admin = self.accounts.admin()?;
        match action {
            RESET_PASSWORD => {
                let password = cell_text(data.get("password"));
                let reset = admin.set_password(id, &password).await;
                reset.map_err(|error| input_failure(error, "password"))?;
                self.emit(AccountLifecycleEvent::PasswordChanged { user_id: id })
                    .await;
                Ok("user.password")
            }
            RESET_TWO_FACTOR => {
                admin.reset_totp(id).await?;
                self.emit(AccountLifecycleEvent::TotpReset { user_id: id })
                    .await;
                Ok("totp.reset")
            }
            DELETE => {
                admin.delete_user(id).await.map_err(write_failure)?;
                (self.revoke)(id).await;
                self.emit(AccountLifecycleEvent::UserDeleted { user_id: id })
                    .await;
                Ok("user.delete")
            }
            DISABLE => {
                admin.set_disabled(id, true).await?;
                self.emit(AccountLifecycleEvent::UserDisabled { user_id: id })
                    .await;
                Ok("user.disable")
            }
            _ => {
                admin.set_disabled(id, false).await?;
                self.emit(AccountLifecycleEvent::UserEnabled { user_id: id })
                    .await;
                Ok("user.enable")
            }
        }
    }
}
