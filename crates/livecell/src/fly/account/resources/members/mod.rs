//! 本租户成员页：列表、按用户名加入已有账户、改角色与移出租户。
//! 授权判定纯调用 `kxed_core::auth::Authorizer`（默认动作 `Account::Action::ManageMembers`），不再内置 `TenantRoles` / `ManagerGuard`。

mod contract;
mod ops;
mod presentation;

use super::recent::Recent;
use super::{admin_log, denied, input_failure, Accounts, Read};
use crate::fly::account::{
    is_valid_account_name, AccountError, AccountLifecycleSink, MemberRecord, SharedAccountService,
};
use crate::fly::resource::authz_error_to_resource_error;
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{cell_text, Text, Viewer};
use serde_json::Value;
use std::marker::PhantomData;
use std::sync::Arc;

const SOURCE: &str = "members_page";
pub const ACTION_MANAGE_MEMBERS: &str = "Account::Action::ManageMembers";

/// 可写入的角色值和本地化标签，按声明顺序显示。成员管理权限仍由 `Authorizer` 判定。
pub trait MemberRoleOptions: Clone + 'static {
    const OPTIONS: &'static [(&'static str, Text)];
}

impl MemberRoleOptions for () {
    const OPTIONS: &'static [(&'static str, Text)] = &[];
}

/// 默认允许手填角色名，应用可用 [`MembersResource::with_role_options`] 限定选择范围。
pub type MembersResource = MembersWithRoles<()>;

/// 新建页与修改角色弹窗共用同一份角色清单。
#[derive(Clone)]
pub struct MembersWithRoles<R> {
    accounts: Accounts,
    action: Arc<str>,
    members: Recent<(String, i64), Option<MemberRecord>>,
    lifecycle: Option<AccountLifecycleSink>,
    roles: PhantomData<fn() -> R>,
}

/// 本次操作的可信范围：调用者、模拟期间的真实操作者与当前所在租户。
pub(super) struct Scope {
    pub(super) actor: i64,
    pub(super) impersonator: Option<i64>,
    pub(super) tenant: String,
}

impl MembersResource {
    pub fn new(service: SharedAccountService, guard: impl AsRef<str>) -> Self {
        Self {
            accounts: Accounts::new(service, guard.as_ref()),
            action: Arc::from(ACTION_MANAGE_MEMBERS),
            members: Recent::default(),
            lifecycle: None,
            roles: PhantomData,
        }
    }

    /// 限定创建和修改时接受的角色。配置为空、值重复或角色名无效时拒绝注册。
    pub fn with_role_options<R: MemberRoleOptions>(self) -> MembersWithRoles<R> {
        let options = R::OPTIONS;
        assert!(!options.is_empty(), "member role options must not be empty");
        for (index, (role, _)) in options.iter().enumerate() {
            assert!(
                is_valid_account_name(role)
                    && role.trim() == *role
                    && options[..index].iter().all(|(other, _)| other != role),
                "member role options must have valid, unique names"
            );
        }
        MembersWithRoles {
            accounts: self.accounts,
            action: self.action,
            members: self.members,
            lifecycle: self.lifecycle,
            roles: PhantomData,
        }
    }
}

impl<R: MemberRoleOptions> MembersWithRoles<R> {
    pub fn with_action(mut self, action: impl Into<Arc<str>>) -> Self {
        self.action = action.into();
        self
    }

    pub fn with_lifecycle(mut self, sink: AccountLifecycleSink) -> Self {
        self.lifecycle = Some(sink);
        self
    }

    async fn scope(&self, viewer: &Viewer) -> Result<Option<Scope>, ResourceError> {
        let (Some(actor), Some(tenant)) = (self.accounts.actor(viewer), viewer.tenant()) else {
            return Ok(None);
        };
        let allowed = viewer
            .can_action(self.action.as_ref())
            .await
            .map_err(authz_error_to_resource_error)?;
        Ok(allowed.then(|| Scope {
            actor,
            impersonator: admin_log::impersonator_of(viewer),
            tenant: tenant.to_owned(),
        }))
    }

    async fn require(&self, viewer: &Viewer) -> Result<Scope, ResourceError> {
        self.scope(viewer).await?.ok_or_else(denied)
    }

    async fn member(
        &self,
        scope: &Scope,
        id: i64,
        read: Read,
    ) -> Result<MemberRecord, ResourceError> {
        let key = (scope.tenant.clone(), id);
        let recent = match read {
            Read::Recent => self.members.get(&key),
            Read::Fresh => None,
        };
        let found = match recent {
            Some(found) => found,
            None => {
                let found = self.lookup(&scope.tenant, id).await?;
                self.members.put(key, found.clone());
                found
            }
        };
        found.ok_or_else(|| AccountError::NotMember.into())
    }

    async fn lookup(&self, tenant: &str, id: i64) -> Result<Option<MemberRecord>, ResourceError> {
        let admin = self.accounts.admin()?;
        let Some(role) = admin.find_role_in_tenant(id, tenant).await? else {
            return Ok(None);
        };
        let account = admin.find_by_id(id).await?;
        Ok(account.map(|account| MemberRecord { account, role }))
    }

    /// 调用者自己的成员关系不在这里改，其余交由 `Authorizer` 放行。
    async fn manages(&self, scope: &Scope, id: i64, read: Read) -> Result<bool, ResourceError> {
        if id == scope.actor {
            return Ok(false);
        }
        let _ = self.member(scope, id, read).await?;
        Ok(true)
    }

    fn parse_role(data: &Value) -> Result<String, ResourceError> {
        let role = cell_text(data.get("role")).trim().to_owned();
        if !is_valid_account_name(&role) {
            return Err(input_failure(AccountError::InvalidName, "role"));
        }
        if !R::OPTIONS.is_empty() && !R::OPTIONS.iter().any(|(name, _)| *name == role) {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-members-role-unknown",
            )
            .on_field("role"));
        }
        Ok(role)
    }
}
