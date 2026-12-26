use super::super::{Read, admin_log, denied, input_failure, page_with_cursor};
use super::presentation::{self, CONFIRMED};
use super::{SOURCE, UsersResource};
use crate::fly::account::{AccountError, AccountRecord, NewAccount, UserListSort, UserSortColumn};
use crate::fly::i18n::text;
use crate::fly::{
    ActionTarget, RecordHeading, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{
    Badge, Color, Infolist, Link, PageLanguage, PreEscaped, Record, RecordPage, Schema, Table,
    TableQuery, TableSort, TableState, Viewer, cell_text,
};
use serde_json::Value;

fn user_sort(query: &TableQuery) -> Result<UserListSort, ResourceError> {
    match query.sort() {
        None => Ok(UserListSort::id_desc()),
        Some(sort) => match sort.column() {
            "id" => Ok(UserListSort::new(UserSortColumn::Id, sort.direction())),
            "username" => Ok(UserListSort::new(
                UserSortColumn::Username,
                sort.direction(),
            )),
            _ => Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        },
    }
}

impl ResourceContract for UsersResource {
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::users())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn record_heading(record: &Value, page: &impl PageLanguage) -> RecordHeading {
        let (key, color) = match record.get("disabled") {
            Some(Value::Bool(true)) => ("fly-users-disabled", Color::Danger),
            _ => ("fly-users-active", Color::Success),
        };
        RecordHeading::new()
            .status(Badge::make(text(page, key, &[])).color(color))
            .subheading(cell_text(record.get("display_name")))
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    fn row_links() -> Vec<Link> {
        vec![presentation::impersonate()]
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_sort(TableSort::descending("id"))
    }

    fn form() -> Schema {
        presentation::form()
    }

    fn infolist(record: &Value) -> Infolist {
        presentation::infolist(record)
    }

    fn detail(record: &Value) -> Schema {
        presentation::detail(record)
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
        if self.authorized_actor(viewer).await?.is_none() {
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

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let actor = self.require_authorized_actor(viewer).await?;
        let sort = user_sort(query)?;
        let per_page = query.per_page().max(1);
        let admin = self.accounts.admin()?;
        let prefix = query.search().trim();
        let project = |account: AccountRecord| {
            let id = account.id;
            let value = self.value(&account, actor);
            self.rows.put(id, Some(account));
            Record::new(id.to_string(), value)
        };
        if !query.uses_cursor() {
            let prefix = (!prefix.is_empty()).then_some(prefix);
            let (rows, total) = admin
                .list_users_page(prefix, sort, query.offset(), u64::from(per_page))
                .await?;
            return Ok(RecordPage::new(rows.into_iter().map(project)).with_total(total));
        }
        let limit = u64::from(per_page) + 1;
        let rows = if prefix.is_empty() {
            admin.list_users_sorted(sort, query.cursor(), limit).await?
        } else {
            admin
                .list_users_by_prefix_sorted(prefix, sort, query.cursor(), limit)
                .await?
        };
        Ok(page_with_cursor(
            rows,
            per_page,
            |account| sort.cursor_for(account),
            project,
        ))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let actor = self.require_authorized_actor(viewer).await?;
        let account = self.account(*id, Read::Recent).await?;
        Ok(self.value(&account, actor))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let actor = self.require_authorized_actor(viewer).await?;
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

    fn actions(&self) -> Vec<ResourceAction> {
        presentation::actions()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let Some(actor) = self.authorized_actor(viewer).await? else {
            return Ok(false);
        };
        match id {
            Some(id) => self.allows(actor, action, *id, Read::Recent).await,
            None => Ok(false),
        }
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let actor = self.require_authorized_actor(viewer).await?;
        let by = admin_log::impersonator_of(viewer);
        let id = match target {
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
