//! 全站用户管理页：列表、按用户名开头搜索、开户、停用与启用、重置密码、清除两步验证和删除。
//! 授权判定纯调用 `kxed_core::auth::Authorizer`（默认动作 `Account::Action::ManageUsers`）。

mod contract;
mod impersonation;
mod presentation;

use super::recent::Recent;
use super::{denied, input_failure, write_failure, Accounts, Read};
use crate::fly::account::{
    AccountError, AccountLifecycleEvent, AccountLifecycleSink, AccountRecord, SharedAccountService,
};
use crate::fly::resource::authz_error_to_resource_error;
use crate::fly::ResourceError;
use crate::sdui::{cell_text, ComponentFuture, Viewer};
use presentation::{DELETE, DISABLE, ENABLE, RESET_PASSWORD, RESET_TWO_FACTOR, REVOKE_SESSIONS};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

type Revoker = Arc<dyn Fn(i64) -> ComponentFuture<'static, ()> + Send + Sync>;

const SOURCE: &str = "users_page";
pub const ACTION_MANAGE_USERS: &str = "Account::Action::ManageUsers";

/// 搜索时按用户名翻页，游标是这一页最后一个用户名。
fn username_cursor(_: i64, row: &Value) -> String {
    cell_text(row.get("username"))
}

/// 全站用户管理资源：纯 `kxed_core::auth` 调用方，不再内置 `Operators` / `TenantRoles` 角色表。
#[derive(Clone)]
pub struct UsersResource {
    accounts: Accounts,
    action: Arc<str>,
    rows: Recent<i64, Option<AccountRecord>>,
    revoke: Revoker,
    lifecycle: Option<AccountLifecycleSink>,
    protected_usernames: Arc<[String]>,
    impersonate: Option<Arc<str>>,
}

impl UsersResource {
    pub fn new<F>(
        service: SharedAccountService,
        guard: impl AsRef<str>,
        revoke_sessions: impl Fn(i64) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Self {
            accounts: Accounts::new(service, guard.as_ref()),
            action: Arc::from(ACTION_MANAGE_USERS),
            rows: Recent::default(),
            revoke: Arc::new(move |user| -> ComponentFuture<'static, ()> {
                Box::pin(revoke_sessions(user))
            }),
            lifecycle: None,
            protected_usernames: Arc::from([]),
            impersonate: None,
        }
    }

    pub fn with_action(mut self, action: impl Into<Arc<str>>) -> Self {
        self.action = action.into();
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

    /// 通过 `Viewer::can_action` 委托 `kxed_core::auth::Authorizer` 判定调用者是否有权管理用户。
    async fn authorized_actor(&self, viewer: &Viewer) -> Result<Option<i64>, ResourceError> {
        let Some(actor) = self.accounts.actor(viewer) else {
            return Ok(None);
        };
        let allowed = viewer
            .can_action(self.action.as_ref())
            .await
            .map_err(authz_error_to_resource_error)?;
        Ok(allowed.then_some(actor))
    }

    async fn require_authorized_actor(&self, viewer: &Viewer) -> Result<i64, ResourceError> {
        self.authorized_actor(viewer).await?.ok_or_else(denied)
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
        let protected = self.is_protected(&account.identifier);
        Ok(match action {
            DISABLE => !account.disabled && !protected,
            ENABLE => account.disabled,
            RESET_TWO_FACTOR => account.totp_enabled,
            RESET_PASSWORD => true,
            REVOKE_SESSIONS => true,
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
            REVOKE_SESSIONS => {
                (self.revoke)(id).await;
                Ok("user.revoke_sessions")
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
