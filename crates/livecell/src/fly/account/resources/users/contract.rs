use super::super::roles::TenantRoles;
use super::super::{admin_log, after, denied, id_cursor, input_failure, page, Cursor, Read};
use super::presentation::{self, CONFIRMED};
use super::{provision, username_cursor, UsersResource, SOURCE};
use crate::fly::account::{AccountError, NewAccount};
use crate::fly::i18n::text;
use crate::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceOperation,
};
use crate::sdui::{
    cell_text, Html, Infolist, Link, PageLanguage, RecordPage, Schema, Table, TableQuery,
    TableState, Viewer,
};
use serde_json::Value;

impl<R: TenantRoles> ResourceContract for UsersResource<R> {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "User".to_owned()
    }

    fn plural_label() -> String {
        "Users".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-users-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-users-plural-label", &[])
    }

    fn icon() -> Option<Html> {
        Some(crate::fly::icons::users())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    fn row_links() -> Vec<Link> {
        vec![presentation::impersonate()]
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

    /// 删除是带密码确认的动作，不经列表与详情页的删除操作。
    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.operator(viewer, Read::Recent).await?.is_none() {
            return Ok(ResourceAccess::none());
        }
        let Some(id) = id else {
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create));
        };
        self.account(*id, Read::Recent).await?;
        Ok(ResourceAccess::none().allow(ResourceOperation::View))
    }

    /// 搜索框里的文字按用户名前缀筛选，与 `fly user list --prefix` 同一规则，按用户名翻页，游标是上一页最后一个用户名；
    /// 不搜索时按 id 翻页。列出的行记进近期读数。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let actor = self.require_operator(viewer, Read::Recent).await?;
        let limit = u64::from(query.per_page()) + 1;
        let admin = self.accounts.admin()?;
        let prefix = query.search().trim();
        let (rows, cursor) = match prefix.is_empty() {
            true => (
                admin.list_users(after(query)?, limit).await?,
                id_cursor as Cursor,
            ),
            false => {
                let rows = admin.list_users_by_prefix(prefix, query.cursor(), limit);
                (rows.await?, username_cursor as Cursor)
            }
        };
        let operators = self.operator_ids().await?;
        let rows = rows
            .into_iter()
            .map(|account| {
                let row = (account.id, self.value(&account, actor, &operators));
                self.rows.put(account.id, Some(account));
                row
            })
            .collect();
        Ok(page(rows, query.per_page(), cursor))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let actor = self.require_operator(viewer, Read::Recent).await?;
        let operators = self.operator_ids().await?;
        let account = self.account(*id, Read::Recent).await?;
        Ok(self.value(&account, actor, &operators))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let actor = self.require_operator(viewer, Read::Fresh).await?;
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
        let created = self.accounts.admin()?.create_user(account).await;
        let user = created.map_err(|error| match error {
            AccountError::PasswordRejected => input_failure(error, "password"),
            other => input_failure(other, "username"),
        })?;
        let by = admin_log::impersonator_of(viewer);
        admin_log::record(SOURCE, actor, by, "user.create", user, None, None);
        Ok(user)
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
        let Some(actor) = self.operator(viewer, Read::Recent).await? else {
            return Ok(false);
        };
        match id {
            Some(id) => self.allows(actor, action, *id, Read::Recent).await,
            None => Ok(
                !self.single_tenant
                    && action == presentation::PROVISION
                    && provision::role::<R>().is_some(),
            ),
        }
    }

    /// 写入前重读调用者与目标账户；停用、重置密码、清除两步验证与删除另要调用者在弹窗里输入自己的密码。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let actor = self.require_operator(viewer, Read::Fresh).await?;
        let by = admin_log::impersonator_of(viewer);
        let id = match target {
            ActionTarget::Page if action == presentation::PROVISION => {
                if self.single_tenant {
                    return Err(denied());
                }
                let (tenant, user) = provision::run::<R>(&self.accounts, data).await?;
                let (tenant, role) = (Some(tenant.as_str()), provision::role::<R>());
                admin_log::record(SOURCE, actor, by, "tenant.provision", user, tenant, role);
                return Ok(());
            }
            ActionTarget::Record(id) => *id,
            _ => return Err(denied()),
        };
        if !self.allows(actor, action, id, Read::Fresh).await? {
            return Err(denied());
        }
        if CONFIRMED.contains(&action) {
            self.accounts.confirm(viewer, data).await?;
        }
        let applied = self.apply(action, id, data).await;
        self.rows.forget(&id);
        admin_log::record(SOURCE, actor, by, applied?, id, None, None);
        Ok(())
    }
}
