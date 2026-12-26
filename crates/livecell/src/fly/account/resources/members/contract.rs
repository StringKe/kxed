use super::super::{Read, admin_log, denied, input_failure, page_with_cursor};
use super::presentation::{self, CHANGE_ROLE, REMOVE, SET_ROLE, value};
use super::{MemberRoleOptions, MembersWithRoles, SOURCE};
use crate::fly::account::{MemberListSort, MemberRecord, MemberSortColumn};
use crate::fly::i18n::text;
use crate::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{
    Infolist, PageLanguage, PreEscaped, Record, RecordPage, Schema, Table, TableQuery, TableSort,
    TableState, Viewer, cell_text,
};
use serde_json::Value;

fn member_sort(query: &TableQuery) -> Result<MemberListSort, ResourceError> {
    match query.sort() {
        None => Ok(MemberListSort::id_desc()),
        Some(sort) => match sort.column() {
            "id" => Ok(MemberListSort::new(MemberSortColumn::Id, sort.direction())),
            "username" => Ok(MemberListSort::new(
                MemberSortColumn::Username,
                sort.direction(),
            )),
            "role" => Ok(MemberListSort::new(
                MemberSortColumn::Role,
                sort.direction(),
            )),
            _ => Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        },
    }
}

impl<R: MemberRoleOptions> ResourceContract for MembersWithRoles<R> {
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
        presentation::table::<R>(state)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_sort(TableSort::descending("id"))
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
        let sort = member_sort(query)?;
        let per_page = query.per_page().max(1);
        let admin = self.accounts.admin()?;
        let project = |member: MemberRecord| {
            let id = member.account.id;
            let row = value(&member, scope.actor);
            self.members.put((scope.tenant.clone(), id), Some(member));
            Record::new(id.to_string(), row)
        };
        if !query.uses_cursor() {
            let (rows, total) = admin
                .list_members_in_tenant_page(
                    &scope.tenant,
                    sort,
                    query.offset(),
                    u64::from(per_page),
                )
                .await?;
            return Ok(RecordPage::new(rows.into_iter().map(project)).with_total(total));
        }
        let limit = u64::from(per_page) + 1;
        let rows = admin
            .list_members_in_tenant_sorted(&scope.tenant, sort, query.cursor(), limit)
            .await?;
        Ok(page_with_cursor(
            rows,
            per_page,
            |member| sort.cursor_for(member),
            project,
        ))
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

    fn actions(&self) -> Vec<ResourceAction> {
        presentation::actions::<R>()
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
            CHANGE_ROLE | SET_ROLE => {
                let role = Self::parse_role(data)?;
                self.change(&scope, *id, Some(&role)).await
            }
            REMOVE => self.change(&scope, *id, None).await,
            _ => Err(denied()),
        }
    }
}
