use super::{decode_grant_id, encode_grant_id, iam_error, OperatorCheck};
use crate::mesh::client::MeshClient;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::store::GrantFilter;
use crate::mesh::iam::types::AppGrant;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    cell_text, Infolist, NumberColumn, NumberEntry, PageLanguage, Record, RecordPage, Schema,
    Table, TableQuery, TableState, TextColumn, TextEntry, TextInput, Textarea, Viewer,
};
use kxed_livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes,
};
use serde_json::{json, Value};
use std::future::Future;

/// 跨应用统一 IAM 授权管理资源，基于 [`MeshIamHub`] 与 `IamStore` trait 实现；
/// 所有写入与撤销均自动向在线子站扇出 `iam.invalidate`（Mesh 关闭时安全 no-op），切 Redis/SQL/Memory 后端无缝可用。
#[derive(Clone)]
pub struct IamGrantsResource {
    hub: MeshIamHub,
    mesh: MeshClient,
    gate: OperatorCheck,
}

impl IamGrantsResource {
    /// 构造授权管理资源；仅对 `operators` 登记的运维开放全量 CRUD。
    pub fn new<F, Fut>(
        hub: MeshIamHub,
        mesh: MeshClient,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        Ok(Self {
            hub,
            mesh,
            gate: OperatorCheck::new(operators, role_of)?,
        })
    }
}

fn grant_to_value(grant: &AppGrant) -> Value {
    let id = encode_grant_id(&grant.user_id, &grant.tenant_id, &grant.app_slug);
    json!({
        "id": id,
        "user_id": grant.user_id,
        "tenant_id": grant.tenant_id,
        "app_slug": grant.app_slug,
        "role": grant.role,
        "permissions": grant.permissions.join(", "),
        "version": grant.version,
    })
}

fn parse_permissions(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::trim))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::String(text)) => text
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_grant_input(data: &Value) -> Result<AppGrant, ResourceError> {
    let required = |key: &str| -> Result<String, ResourceError> {
        data.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid))
    };
    let user_id = required("user_id")?;
    let tenant_id = required("tenant_id")?;
    let app_slug = required("app_slug")?;
    let role = required("role")?;
    let permissions = parse_permissions(data.get("permissions"));
    Ok(AppGrant::new(user_id, tenant_id, app_slug, role).with_permissions(permissions))
}

impl ResourceContract for IamGrantsResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("iam-grants")
    }

    fn label() -> String {
        "IAM Grant".to_owned()
    }

    fn plural_label() -> String {
        "IAM Grants".to_owned()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        let user = cell_text(record.get("user_id"));
        let app = cell_text(record.get("app_slug"));
        format!("{user} @ {app}")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .column(TextColumn::make("user_id").label("User").nowrap())
            .column(TextColumn::make("tenant_id").label("Tenant").nowrap())
            .column(TextColumn::make("app_slug").label("App").nowrap())
            .column(TextColumn::make("role").label("Role").nowrap())
            .column(TextColumn::make("permissions").label("Permissions"))
            .column(NumberColumn::make("version").label("Version"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("user_id").label("User ID").required())
            .component(TextInput::make("tenant_id").label("Tenant ID").required())
            .component(
                TextInput::make("app_slug")
                    .label("App Slug (* for super admin)")
                    .required(),
            )
            .component(TextInput::make("role").label("Role").required())
            .component(
                Textarea::make("permissions")
                    .label("Permissions (comma or newline separated)"),
            )
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .entry(TextEntry::make("user_id").label("User ID").copyable())
            .entry(TextEntry::make("tenant_id").label("Tenant ID").copyable())
            .entry(TextEntry::make("app_slug").label("App Slug").copyable())
            .entry(TextEntry::make("role").label("Role"))
            .entry(TextEntry::make("permissions").label("Permissions"))
            .entry(NumberEntry::make("version").label("Version"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.gate.is_operator(viewer).await? {
            Ok(ResourceAccess::all())
        } else {
            Ok(ResourceAccess::none())
        }
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let filter_str = |key: &str| {
            query
                .filters()
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let search = query.search().trim();
        let filter = GrantFilter {
            user_id: filter_str("user_id"),
            tenant_id: filter_str("tenant_id"),
            app_slug: filter_str("app_slug"),
            search: (!search.is_empty()).then(|| search.to_owned()),
        };
        let per_page = query.per_page().max(1);
        let offset = u64::from(query.page().saturating_sub(1)).saturating_mul(u64::from(per_page));
        let limit = u64::from(per_page);
        let page = self
            .hub
            .list_grants(filter, offset, limit)
            .await
            .map_err(iam_error)?;
        let records = page.items.iter().map(|grant| {
            let value = grant_to_value(grant);
            let id = cell_text(value.get("id"));
            Record::new(id, value)
        });
        Ok(RecordPage::new(records).with_total(page.total))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let (user_id, tenant_id, app_slug) =
            decode_grant_id(id).ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        self.hub
            .get_grant(&user_id, &tenant_id, &app_slug)
            .await
            .map_err(iam_error)?
            .map(|grant| grant_to_value(&grant))
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<String, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let grant = parse_grant_input(data)?;
        let saved = self.hub.grant(&self.mesh, grant).await.map_err(iam_error)?;
        Ok(encode_grant_id(&saved.user_id, &saved.tenant_id, &saved.app_slug))
    }

    async fn update(
        &self,
        viewer: &Viewer,
        id: &String,
        data: &Value,
    ) -> Result<(), ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let (user_id, tenant_id, app_slug) =
            decode_grant_id(id).ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let role = data
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid))?
            .to_owned();
        let permissions = parse_permissions(data.get("permissions"));
        let grant = AppGrant::new(user_id, tenant_id, app_slug, role).with_permissions(permissions);
        let _ = self.hub.grant(&self.mesh, grant).await.map_err(iam_error)?;
        Ok(())
    }

    async fn delete(&self, viewer: &Viewer, id: &String) -> Result<(), ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let (user_id, tenant_id, app_slug) =
            decode_grant_id(id).ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let removed = self
            .hub
            .revoke(&self.mesh, &user_id, &tenant_id, &app_slug)
            .await
            .map_err(iam_error)?;
        if removed {
            Ok(())
        } else {
            Err(ResourceError::operation(ResourceErrorKind::NotFound))
        }
    }
}
