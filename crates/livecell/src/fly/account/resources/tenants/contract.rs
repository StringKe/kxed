use super::super::{admin_log, denied, page_with_cursor};
use super::{presentation, TenantsResource, SOURCE};
use crate::fly::account::{AccountError, AccountTenant, TenantListSort, TenantSortColumn};
use crate::fly::i18n::text;
use crate::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
    ResourceRoutes,
};
use crate::sdui::{
    cell_text, Infolist, PageLanguage, PreEscaped, Record, RecordPage, Schema, Table, TableQuery,
    TableSort, TableState, Viewer,
};
use serde_json::Value;

fn tenant_sort(query: &TableQuery) -> Result<TenantListSort, ResourceError> {
    match query.sort() {
        None => Ok(TenantListSort::id_asc()),
        Some(sort) => match sort.column() {
            "id" => Ok(TenantListSort::new(TenantSortColumn::Id, sort.direction())),
            "name" => Ok(TenantListSort::new(
                TenantSortColumn::Name,
                sort.direction(),
            )),
            _ => Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        },
    }
}

impl ResourceContract for TenantsResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("tenants")
    }

    fn label() -> String {
        "Tenant".to_owned()
    }

    fn plural_label() -> String {
        "Tenants".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-tenants-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-tenants-plural-label", &[])
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::tenants())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        let name = cell_text(record.get("name"));
        if name.is_empty() {
            cell_text(record.get("id"))
        } else {
            name
        }
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_sort(TableSort::ascending("id"))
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
        id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.authorized_actor(viewer).await?.is_none() {
            return Ok(ResourceAccess::none());
        }
        if let Some(id) = id {
            let found = self.accounts.admin()?.find_tenant(id).await?;
            if found.is_none() {
                return Err(AccountError::NotFound.into());
            }
            return Ok(ResourceAccess::none().allow(ResourceOperation::View));
        }
        let access = ResourceAccess::none().allow(ResourceOperation::List);
        Ok(if self.initial_role.is_some() {
            access.allow(ResourceOperation::Create)
        } else {
            access
        })
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let _actor = self.require_authorized_actor(viewer).await?;
        let sort = tenant_sort(query)?;
        let per_page = query.per_page().max(1);
        let admin = self.accounts.admin()?;
        let project =
            |tenant: AccountTenant| Record::new(tenant.id.clone(), presentation::value(&tenant));
        if !query.uses_cursor() {
            let (rows, total) = admin
                .list_tenants_page(sort, query.offset(), u64::from(per_page))
                .await?;
            return Ok(RecordPage::new(rows.into_iter().map(project)).with_total(total));
        }
        let limit = u64::from(per_page) + 1;
        let rows = admin
            .list_tenants_sorted(sort, query.cursor(), limit)
            .await?;
        Ok(page_with_cursor(
            rows,
            per_page,
            |tenant| sort.cursor_for(tenant),
            project,
        ))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        let _actor = self.require_authorized_actor(viewer).await?;
        let tenant = self
            .accounts
            .admin()?
            .find_tenant(id)
            .await?
            .ok_or(AccountError::NotFound)?;
        Ok(presentation::value(&tenant))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<String, ResourceError> {
        let actor = self.require_authorized_actor(viewer).await?;
        let role = self.initial_role.as_deref().ok_or_else(denied)?;
        let (tenant_id, first_user) = self.provision(data, role).await?;
        let by = admin_log::impersonator_of(viewer);
        admin_log::record(
            SOURCE,
            actor,
            by,
            "tenant.create",
            first_user,
            Some(tenant_id.as_str()),
            Some(role),
        );
        Ok(tenant_id)
    }
}
