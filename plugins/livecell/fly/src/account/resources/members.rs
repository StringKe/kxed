//! 本租户成员页：列表、按用户名加入已有账户、改角色与移出租户。租户只取自 `Viewer::tenant()`，
//! 记录 id、表单与动作参数都不参与租户判定，写入一律带这个租户；别的租户的成员在这里不存在。

use super::{admin, after, caller, input_failure, page, status_column};
use crate::account::{AccountError, MemberRecord, SharedAccountService, MAX_ACCOUNT_NAME_CHARS};
use crate::i18n::{msg, text};
use crate::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::{
    cell_text, BadgeColumn, Color, Infolist, Modal, PageLanguage, RecordPage, Rule, Schema, Table,
    TableQuery, TableState, TextColumn, TextEntry, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::sync::Arc;

const CHANGE_ROLE: &str = "change_role";
const REMOVE: &str = "remove";

/// service 用 `FlyAccounts::members_resource` 给出的那一份，或应用自己持有的 `SharedAccountService`。
#[derive(Clone)]
pub struct MembersResource {
    service: SharedAccountService,
    managers: Arc<[String]>,
}

/// 本次操作的可信范围：调用者与他当前所在的租户，角色已按 `managers` 核对过。
struct Scope {
    caller: i64,
    tenant: String,
}

impl MembersResource {
    /// `managers` 是能管理本租户成员的角色，例如 `["admin"]`；角色不在其中的成员看不到这一页。
    pub fn new(
        service: SharedAccountService,
        managers: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            service,
            managers: managers.into_iter().map(Into::into).collect(),
        }
    }

    async fn scope(&self, viewer: &Viewer) -> Result<Option<Scope>, ResourceError> {
        let (Some(caller), Some(tenant)) = (caller(viewer), viewer.tenant()) else {
            return Ok(None);
        };
        let role = admin(&self.service)?.role(caller, tenant).await?;
        let manager = role.is_some_and(|role| self.managers.contains(&role));
        Ok(manager.then(|| Scope {
            caller,
            tenant: tenant.to_owned(),
        }))
    }

    async fn require(&self, viewer: &Viewer) -> Result<Scope, ResourceError> {
        let scope = self.scope(viewer).await?;
        scope.ok_or_else(|| ResourceError::operation(ResourceErrorKind::Denied))
    }

    /// 不是这个租户的成员与账户不存在一样是找不到，不透露它在别的租户里。
    async fn member(&self, scope: &Scope, id: i64) -> Result<Value, ResourceError> {
        let admin = admin(&self.service)?;
        let role = admin.role(id, &scope.tenant).await?;
        let role = role.ok_or(AccountError::NotMember)?;
        let account = admin.find_by_id(id).await?;
        let account = account.ok_or(AccountError::NotMember)?;
        Ok(value(&MemberRecord { account, role }))
    }

    /// 调用者自己的成员关系不在这里改，免得最后一个管理员把自己移出或降级。
    async fn allows(&self, scope: &Scope, id: i64) -> Result<bool, ResourceError> {
        if id == scope.caller {
            return Ok(false);
        }
        self.member(scope, id).await.map(drop)?;
        Ok(true)
    }
}

fn value(member: &MemberRecord) -> Value {
    json!({
        "id": member.account.id,
        "username": member.account.username,
        "display_name": member.account.display_name,
        "role": member.role,
        "disabled": member.account.disabled,
    })
}

fn role_field() -> TextInput {
    TextInput::make("role")
        .label(msg("fly-members-role"))
        .helper_text(msg("fly-members-role-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim()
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

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("username").label(msg("fly-accounts-username")))
            .column(TextColumn::make("display_name").label(msg("fly-accounts-display-name")))
            .column(BadgeColumn::make("role").label(msg("fly-members-role")))
            .column(status_column())
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    /// 新建就是把已有账户加进本租户：开户在账户页或 `fly user create`，这里只认用户名。
    fn form() -> Schema {
        let username = TextInput::make("username")
            .label(msg("fly-accounts-username"))
            .helper_text(msg("fly-members-username-hint"))
            .rule(Rule::required())
            .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
            .trim();
        Schema::new().component(username).component(role_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("username").label(msg("fly-accounts-username")))
            .entry(TextEntry::make("display_name").label(msg("fly-accounts-display-name")))
            .entry(TextEntry::make("role").label(msg("fly-members-role")))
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
                self.member(&scope, *id).await?;
                Ok(none.allow(ResourceOperation::View))
            }
        }
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let scope = self.require(viewer).await?;
        let limit = u64::from(query.per_page()) + 1;
        let rows = admin(&self.service)?
            .list_members(&scope.tenant, after(query)?, limit)
            .await?;
        let rows = rows
            .iter()
            .map(|member| (member.account.id, value(member)))
            .collect();
        Ok(page(rows, query.per_page()))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let scope = self.require(viewer).await?;
        self.member(&scope, *id).await
    }

    /// 已是成员时不改它的角色，提示改用「改角色」；角色不合名字规则时落到角色字段上。
    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let scope = self.require(viewer).await?;
        let admin = admin(&self.service)?;
        let username = cell_text(data.get("username"));
        let role = cell_text(data.get("role")).trim().to_owned();
        let Some(user) = admin.user_id(username.trim()).await? else {
            let unknown =
                ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user");
            return Err(unknown.on_field("username"));
        };
        if admin.role(user, &scope.tenant).await?.is_some() {
            let taken =
                ResourceError::builtin(ResourceErrorKind::Conflict, "fly-members-already-member");
            return Err(taken.on_field("username"));
        }
        let added = admin.add_member(user, &scope.tenant, &role).await;
        added.map_err(|error| input_failure(error, "role"))?;
        Ok(user)
    }

    /// 改角色与移出是单独的动作，没有编辑表单。
    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &i64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Err(ResourceError::operation(ResourceErrorKind::Denied))
    }

    async fn delete(&self, _viewer: &Viewer, _id: &i64) -> Result<(), ResourceError> {
        Err(ResourceError::operation(ResourceErrorKind::Denied))
    }

    fn actions() -> Vec<ResourceAction> {
        let change = Modal::make(msg("fly-members-change-role-heading"))
            .description(msg("fly-members-change-role-description"))
            .schema([role_field()])
            .submit_label(msg("fly-members-change-role"));
        vec![
            ResourceAction::new(CHANGE_ROLE, ActionScope::Record)
                .configure(|action| action.label(msg("fly-members-change-role")).modal(change)),
            ResourceAction::new(REMOVE, ActionScope::Record).configure(|action| {
                action
                    .label(msg("fly-members-remove"))
                    .color(Color::Danger)
                    .requires_confirmation()
                    .modal_heading(msg("fly-members-remove-heading"))
                    .modal_description(msg("fly-members-remove-description"))
                    .modal_submit_label(msg("fly-members-remove"))
            }),
        ]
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
        self.allows(&scope, *id).await
    }

    /// 写入带着 viewer 的租户执行；确认之后成员关系已被别人移除时是找不到，不是成功。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let scope = self.require(viewer).await?;
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        };
        if !self.allows(&scope, *id).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let admin = admin(&self.service)?;
        match action {
            CHANGE_ROLE => {
                let role = cell_text(data.get("role")).trim().to_owned();
                let changed = admin.set_role(*id, &scope.tenant, &role).await;
                changed.map_err(|error| input_failure(error, "role"))
            }
            REMOVE => {
                let removed = admin.remove_member(*id, &scope.tenant).await?;
                removed
                    .then_some(())
                    .ok_or_else(|| AccountError::NotMember.into())
            }
            _ => Err(ResourceError::operation(ResourceErrorKind::Denied)),
        }
    }
}
