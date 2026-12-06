//! 本租户成员页：列表、按用户名加入已有账户、改角色与移出租户。租户只取自 `Viewer::tenant()`，记录 id、表单与动作参数都不参与租户判定，写入一律带这个租户；别的租户的成员在这里不存在。

mod presentation;

use super::recent::Recent;
use super::roles::{self, TenantRoles};
use super::{admin_log, after, denied, id_cursor, input_failure, page, Accounts, Read};
use crate::fly::account::{
    AccountError, AccountLifecycleEvent, AccountLifecycleSink, FlyActor, ManagerGuard,
    MemberRecord, SharedAccountService,
};
use crate::fly::i18n::text;
use crate::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{
    cell_text, Html, Infolist, PageLanguage, RecordPage, Schema, Table, TableQuery, TableState,
    Viewer,
};
use presentation::{value, CHANGE_ROLE, REMOVE};
use serde_json::Value;
use std::marker::PhantomData;

const SOURCE: &str = "members_page";

/// `R` 是应用的租户角色，见 [`TenantRoles`]；`R` 里的管理员角色能打开这一页，角色不在 `R` 里的成员（未登记角色与运维角色）不归这一页管。
/// service 与 guard 用 `FlyAccounts::members_resource` 给出的那一份。
pub struct MembersResource<R> {
    accounts: Accounts,
    members: Recent<(String, i64), Option<MemberRecord>>,
    lifecycle: Option<AccountLifecycleSink>,
    roles: PhantomData<fn() -> R>,
}

impl<R> Clone for MembersResource<R> {
    fn clone(&self) -> Self {
        Self { accounts: self.accounts.clone(), members: self.members.clone(), lifecycle: self.lifecycle.clone(), roles: PhantomData }
    }
}

/// 本次操作的可信范围：调用者、模拟期间的真实操作者、他当前所在的租户与他的角色在 `R::ROLES` 里的位置。
struct Scope {
    actor: i64,
    impersonator: Option<i64>,
    tenant: String,
    rank: usize,
}

impl<R: TenantRoles> MembersResource<R> {
    /// `guard` 是这套账户所属的 guard，viewer 属于别的 guard 时这一页对他不存在。
    pub fn new(service: SharedAccountService, guard: impl AsRef<str>) -> Self {
        Self { accounts: Accounts::new(service, guard.as_ref()), members: Recent::default(), lifecycle: None, roles: PhantomData }
    }
    pub fn with_lifecycle(mut self, sink: AccountLifecycleSink) -> Self { self.lifecycle = Some(sink); self }

    async fn scope(&self, viewer: &Viewer, read: Read) -> Result<Option<Scope>, ResourceError> {
        let (Some(actor), Some(tenant)) = (self.accounts.actor(viewer), viewer.tenant()) else {
            return Ok(None);
        };
        let role = self.accounts.find_role(actor, tenant, read).await?;
        Ok(role
            .filter(|role| roles::is_manager::<R>(role))
            .map(|role| Scope {
                actor,
                impersonator: admin_log::impersonator_of(viewer),
                tenant: tenant.to_owned(),
                rank: roles::rank::<R>(&role),
            }))
    }

    async fn require(&self, viewer: &Viewer, read: Read) -> Result<Scope, ResourceError> {
        self.scope(viewer, read).await?.ok_or_else(denied)
    }

    /// 不是这个租户的成员与账户不存在一样是找不到，不透露它在别的租户里。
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

    /// 调用者自己的成员关系不在这里改；角色高于调用者或不在 `R` 里的成员也不归他管，与事务里的 `ManagerGuard::check` 同一个结论。
    async fn manages(&self, scope: &Scope, id: i64, read: Read) -> Result<bool, ResourceError> {
        if id == scope.actor {
            return Ok(false);
        }
        let member = self.member(scope, id, read).await?;
        let rank = roles::rank::<R>(&member.role);
        Ok(rank != usize::MAX && rank >= scope.rank)
    }

    /// 新角色要在 `R::ROLES` 里，且不高于调用者自己的角色；不合时错误落在角色字段上。
    fn grantable(scope: &Scope, data: &Value) -> Result<String, ResourceError> {
        let role = cell_text(data.get("role")).trim().to_owned();
        let key = match roles::rank::<R>(&role) {
            usize::MAX => "fly-members-role-unknown",
            rank if rank < scope.rank => "fly-members-role-above-yours",
            _ => return Ok(role),
        };
        Err(ResourceError::builtin(ResourceErrorKind::Invalid, key).on_field("role"))
    }

    /// 改角色（`role` 为新角色）或移出；改动会让租户里没有管理员时什么都不改，页面显示 `LastManager` 的文案。
    /// 上面按读数判定的授予上限与可管范围，在写入的事务里按锁住的行再判一次，调用者与目标在其间被别人改了角色时不写。
    async fn change(
        &self,
        scope: &Scope,
        id: i64,
        role: Option<&str>,
    ) -> Result<(), ResourceError> {
        let managers = R::managers();
        let guard = ManagerGuard::keep(&managers).ok_or_else(denied)?;
        let guard = guard.with_actor(FlyActor::trusted_unchecked(scope.actor), R::ROLES);
        let admin = self.accounts.admin()?;
        let changed = match role {
            Some(role) => admin.update_member_in_tenant(id, &scope.tenant, role, guard).await,
            None => admin.remove_member_in_tenant(id, &scope.tenant, guard).await,
        };
        self.members.forget(&(scope.tenant.clone(), id));
        changed.map_err(|error| match error {
            AccountError::Denied => denied(),
            other => input_failure(other, "role"),
        })?;
        let (action, event) = match role {
            Some(role) => ("member.update", AccountLifecycleEvent::MemberRoleChanged { user_id: id, tenant_id: scope.tenant.clone(), role: role.to_owned() }),
            None => ("member.remove", AccountLifecycleEvent::MemberRemoved { user_id: id, tenant_id: scope.tenant.clone() }),
        };
        if let Some(sink) = &self.lifecycle {
            sink(event).await;
        }
        let tenant = Some(scope.tenant.as_str());
        admin_log::record(
            SOURCE,
            scope.actor,
            scope.impersonator,
            action,
            id,
            tenant,
            role,
        );
        Ok(())
    }
}

impl<R: TenantRoles> ResourceContract for MembersResource<R> {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Member".to_owned()
    }

    fn plural_label() -> String {
        "Members".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-members-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-members-plural-label", &[])
    }

    fn icon() -> Option<Html> {
        Some(crate::fly::icons::members())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn table(state: &TableState) -> Table {
        presentation::table::<R>(state)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        presentation::form::<R>()
    }

    fn infolist(record: &Value) -> Infolist {
        presentation::infolist::<R>(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let Some(scope) = self.scope(viewer, Read::Recent).await? else {
            return Ok(ResourceAccess::none());
        };
        let none = ResourceAccess::none();
        match id {
            None => Ok(none
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create)),
            Some(id) => {
                self.member(&scope, *id, Read::Recent).await?;
                Ok(none.allow(ResourceOperation::View))
            }
        }
    }

    /// 列出的行记进近期读数，同一次 mount 里逐行的 `access` 与 `authorize_action` 不再查库。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let scope = self.require(viewer, Read::Recent).await?;
        let limit = u64::from(query.per_page()) + 1;
        let rows = self
            .accounts
            .admin()?
            .list_members_in_tenant(&scope.tenant, after(query)?, limit)
            .await?;
        let rows = rows
            .into_iter()
            .map(|member| {
                let row = (member.account.id, value(&member, scope.actor));
                self.members
                    .put((scope.tenant.clone(), member.account.id), Some(member));
                row
            })
            .collect();
        Ok(page(rows, query.per_page(), id_cursor))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let scope = self.require(viewer, Read::Recent).await?;
        let member = self.member(&scope, *id, Read::Recent).await?;
        Ok(value(&member, scope.actor))
    }

    /// 已是成员时不改它的角色，提示改用「修改角色」；同时提交的两次加入只有一次成功，另一次同样是已是成员。
    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let scope = self.require(viewer, Read::Fresh).await?;
        let role = Self::grantable(&scope, data)?;
        let admin = self.accounts.admin()?;
        let username = cell_text(data.get("username"));
        let Some(user) = admin.find_user_id(username.trim()).await? else {
            let unknown =
                ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user");
            return Err(unknown.on_field("username"));
        };
        let added = admin.add_member_in_tenant(user, &scope.tenant, &role).await;
        self.members.forget(&(scope.tenant.clone(), user));
        if added.map_err(|error| input_failure(error, "role"))? {
            let (tenant, role) = (Some(scope.tenant.as_str()), Some(role.as_str()));
            let (actor, impersonator) = (scope.actor, scope.impersonator);
            admin_log::record(
                SOURCE,
                actor,
                impersonator,
                "member.add",
                user,
                tenant,
                role,
            );
            return Ok(user);
        }
        let taken =
            ResourceError::builtin(ResourceErrorKind::Conflict, "fly-members-already-member");
        Err(taken.on_field("username"))
    }

    /// 改角色与移出是单独的动作，没有编辑表单与删除。
    fn actions() -> Vec<ResourceAction> {
        presentation::actions::<R>()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        _action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let (Some(scope), Some(id)) = (self.scope(viewer, Read::Recent).await?, id) else {
            return Ok(false);
        };
        self.manages(&scope, *id, Read::Recent).await
    }

    /// 写入前重读调用者与目标行，带着 viewer 的租户执行；确认之后成员关系已被别人移除时是找不到，不是成功。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let scope = self.require(viewer, Read::Fresh).await?;
        let ActionTarget::Record(id) = target else {
            return Err(denied());
        };
        if !self.manages(&scope, *id, Read::Fresh).await? {
            return Err(denied());
        }
        match action {
            CHANGE_ROLE => {
                let role = Self::grantable(&scope, data)?;
                self.change(&scope, *id, Some(&role)).await
            }
            REMOVE => self.change(&scope, *id, None).await,
            _ => Err(denied()),
        }
    }
}
