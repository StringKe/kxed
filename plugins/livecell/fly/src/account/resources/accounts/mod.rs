//! 全站账户页：列表、按用户名开头搜索、开户、停用与启用、重置密码和删除。这些操作对账户所在的全部租户都生效，
//! 所以只对运维租户里持有运维角色的调用者开放，租户管理员管自己的成员用 [`super::MembersResource`]。

mod presentation;

use super::{admin, after, caller, input_failure, page, write_failure};
use crate::account::{AccountError, AccountRecord, NewAccount, SharedAccountService};
use crate::i18n::text;
use crate::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::{
    cell_text, Infolist, PageLanguage, RecordPage, Schema, Table, TableQuery, TableState, Viewer,
};
use presentation::{value, DISABLE, ENABLE, RESET_PASSWORD};
use serde_json::Value;
use std::sync::Arc;

/// service 用 `FlyAccounts::accounts_resource` 给出的那一份，或应用自己持有的 `SharedAccountService`。
#[derive(Clone)]
pub struct AccountsResource {
    service: SharedAccountService,
    operators: Arc<(String, String)>,
}

impl AccountsResource {
    /// 调用者当前所在的租户是 `tenant`、且在其中的角色是 `role` 时才能打开这一页，其他人在导航里看不到它。
    pub fn new(
        service: SharedAccountService,
        tenant: impl Into<String>,
        role: impl Into<String>,
    ) -> Self {
        Self {
            service,
            operators: Arc::new((tenant.into(), role.into())),
        }
    }

    /// 返回调用者的账户 id；每次都重读成员表，角色被撤销后下一次操作就被拒绝。
    async fn operator(&self, viewer: &Viewer) -> Result<Option<i64>, ResourceError> {
        let (tenant, role) = &*self.operators;
        let in_tenant = viewer.tenant() == Some(tenant.as_str());
        let Some(caller) = caller(viewer).filter(|_| in_tenant) else {
            return Ok(None);
        };
        let current = admin(&self.service)?.role(caller, tenant).await?;
        Ok((current.as_deref() == Some(role.as_str())).then_some(caller))
    }

    async fn require_operator(&self, viewer: &Viewer) -> Result<i64, ResourceError> {
        let operator = self.operator(viewer).await?;
        operator.ok_or_else(|| ResourceError::operation(ResourceErrorKind::Denied))
    }

    async fn account(&self, id: i64) -> Result<AccountRecord, ResourceError> {
        let found = admin(&self.service)?.find_by_id(id).await?;
        found.ok_or_else(|| AccountError::NotFound.into())
    }

    /// 停用只给启用中的账户，启用只给停用的账户；调用者自己的账户在账户页改，这里不给任何动作。
    async fn allows(&self, operator: i64, action: &str, id: i64) -> Result<bool, ResourceError> {
        if id == operator {
            return Ok(false);
        }
        let account = self.account(id).await?;
        Ok(match action {
            DISABLE => !account.disabled,
            ENABLE => account.disabled,
            RESET_PASSWORD => true,
            _ => false,
        })
    }
}

impl ResourceContract for AccountsResource {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Account".to_owned()
    }

    fn plural_label() -> String {
        "Accounts".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-accounts-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-accounts-plural-label", &[])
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
        let Some(operator) = self.operator(viewer).await? else {
            return Ok(ResourceAccess::none());
        };
        let Some(id) = id else {
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create));
        };
        self.account(*id).await?;
        let access = ResourceAccess::none().allow(ResourceOperation::View);
        if *id == operator {
            return Ok(access);
        }
        Ok(access.allow(ResourceOperation::Delete))
    }

    /// 搜索框里的文字按用户名前缀筛选，与 `fly user list --prefix` 同一规则。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.require_operator(viewer).await?;
        let prefix = Some(query.search().trim()).filter(|prefix| !prefix.is_empty());
        let limit = u64::from(query.per_page()) + 1;
        let rows = admin(&self.service)?
            .list_users(prefix, after(query)?, limit)
            .await?;
        let rows = rows
            .iter()
            .map(|account| (account.id, value(account)))
            .collect();
        Ok(page(rows, query.per_page()))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        self.require_operator(viewer).await?;
        Ok(value(&self.account(*id).await?))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        self.require_operator(viewer).await?;
        let username = cell_text(data.get("username")).trim().to_owned();
        let display_name = cell_text(data.get("display_name")).trim().to_owned();
        let password = cell_text(data.get("password"));
        let account = NewAccount {
            username: &username,
            display_name: Some(display_name.as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or(&username),
            password: &password,
        };
        let created = admin(&self.service)?.create_user(account).await;
        created.map_err(|error| match error {
            AccountError::PasswordRejected => input_failure(error, "password"),
            other => input_failure(other, "username"),
        })
    }

    /// 没有编辑表单：显示名由本人在账户页改，停用与重置密码是单独的动作。
    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &i64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Err(ResourceError::operation(ResourceErrorKind::Denied))
    }

    /// 账户的会话在下一次校验时失效；业务表经外键引用它时什么都不删，提示先处理引用行。
    async fn delete(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        if self.require_operator(viewer).await? == *id {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let deleted = admin(&self.service)?.delete_user(*id).await;
        deleted.map_err(write_failure)
    }

    fn actions() -> Vec<ResourceAction> {
        presentation::actions()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let (Some(operator), Some(id)) = (self.operator(viewer).await?, id) else {
            return Ok(false);
        };
        self.allows(operator, action, *id).await
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let operator = self.require_operator(viewer).await?;
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        };
        if !self.allows(operator, action, *id).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let admin = admin(&self.service)?;
        match action {
            RESET_PASSWORD => {
                let password = cell_text(data.get("password"));
                let reset = admin.set_password(*id, &password).await;
                reset.map_err(|error| input_failure(error, "password"))
            }
            _ => Ok(admin.set_disabled(*id, action == DISABLE).await?),
        }
    }
}
