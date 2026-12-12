//! 本租户成员页：列表、按用户名加入已有账户、改角色与移出租户。
//! 授权判定纯调用 `kxed_core::auth::Authorizer`（默认动作 `Account::Action::ManageMembers`），不再内置 `TenantRoles` / `ManagerGuard`。

mod ops;
mod presentation;

use super::recent::Recent;
use super::{admin_log, after, denied, id_cursor, input_failure, page, Accounts, Read};
use crate::fly::account::{
    is_valid_account_name, AccountError, AccountLifecycleSink, MemberRecord, SharedAccountService,
};
use crate::fly::i18n::text;
use crate::fly::resource::authz_error_to_resource_error;
use crate::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{
    cell_text, Infolist, PageLanguage, PreEscaped, RecordPage, Schema, Table, TableQuery,
    TableState, Viewer,
};
use presentation::{value, CHANGE_ROLE, REMOVE};
use serde_json::Value;
use std::sync::Arc;

const SOURCE: &str = "members_page";
pub const ACTION_MANAGE_MEMBERS: &str = "Account::Action::ManageMembers";

/// 本租户成员管理资源（纯 `kxed_core::auth` 调用方）。
#[derive(Clone)]
pub struct MembersResource {
    accounts: Accounts,
    action: Arc<str>,
    members: Recent<(String, i64), Option<MemberRecord>>,
    lifecycle: Option<AccountLifecycleSink>,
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
        }
    }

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
        Ok(role)
    }
}

impl ResourceContract for MembersResource {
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::members())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        presentation::form()
    }

    fn infolist(record: &Value) -> Infolist {
        presentation::infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let Some(scope) = self.scope(viewer).await? else {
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

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let scope = self.require(viewer).await?;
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
        let scope = self.require(viewer).await?;
        let member = self.member(&scope, *id, Read::Recent).await?;
        Ok(value(&member, scope.actor))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let scope = self.require(viewer).await?;
        let role = Self::parse_role(data)?;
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

    fn actions() -> Vec<ResourceAction> {
        presentation::actions()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        _action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let (Some(scope), Some(id)) = (self.scope(viewer).await?, id) else {
            return Ok(false);
        };
        self.manages(&scope, *id, Read::Recent).await
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let scope = self.require(viewer).await?;
        let ActionTarget::Record(id) = target else {
            return Err(denied());
        };
        if !self.manages(&scope, *id, Read::Fresh).await? {
            return Err(denied());
        }
        match action {
            CHANGE_ROLE => {
                let role = Self::parse_role(data)?;
                self.change(&scope, *id, Some(&role)).await
            }
            REMOVE => self.change(&scope, *id, None).await,
            _ => Err(denied()),
        }
    }
}
