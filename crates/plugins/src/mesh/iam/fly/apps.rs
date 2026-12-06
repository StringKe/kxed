use super::{iam_error, OperatorCheck};
use crate::mesh::client::MeshClient;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::types::AppManifest;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    cell_text, Infolist, NumberColumn, NumberEntry, PageLanguage, Record, RecordPage, Schema,
    Table, TableQuery, TableState, TextColumn, TextEntry, TextInput, Textarea, Viewer,
};
use kxed_livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
    ResourceRoutes,
};
use serde_json::{json, Value};
use std::future::Future;

/// 跨应用统一 IAM 已注册子应用管理资源，直接读取 [`MeshIamHub`]（兼容内存/SQL/Redis 全后端）。
#[derive(Clone)]
pub struct IamAppsResource {
    hub: MeshIamHub,
    mesh: Option<MeshClient>,
    gate: OperatorCheck,
}

impl IamAppsResource {
    /// 构造已注册子应用管理资源；仅对 `operators` 登记的运维开放查看、编辑展示元数据与下线移除。
    pub fn new<F, Fut>(
        hub: MeshIamHub,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        Ok(Self {
            hub,
            mesh: None,
            gate: OperatorCheck::new(operators, role_of)?,
        })
    }

    /// 绑定 [`MeshClient`]：编辑应用分类、父级目录或排序后自动向全站在线子站扇出 `iam.invalidate`。
    #[must_use]
    pub fn with_mesh(mut self, mesh: MeshClient) -> Self {
        self.mesh = Some(mesh);
        self
    }
}

fn manifest_to_value(app: &AppManifest) -> Value {
    let roles_summary = app.roles.join(", ");
    let perms_summary = app
        .permissions
        .iter()
        .map(|p| p.key.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    json!({
        "app_slug": app.app_slug,
        "display_name": app.display_name,
        "admin_url": app.admin_url,
        "description": app.description.clone().unwrap_or_default(),
        "icon": app.icon.clone().unwrap_or_default(),
        "category": app.category.clone().unwrap_or_default(),
        "parent": app.parent.clone().unwrap_or_default(),
        "sort_order": app.sort_order,
        "roles_count": app.roles.len(),
        "permissions_count": app.permissions.len(),
        "roles": roles_summary,
        "permissions": perms_summary,
    })
}

fn optional_trimmed(data: &Value, key: &str) -> Option<String> {
    data.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_sort_order(data: &Value, fallback: i32) -> Result<i32, ResourceError> {
    match data.get("sort_order") {
        None | Some(Value::Null) => Ok(fallback),
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid)),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(0)
            } else {
                trimmed
                    .parse::<i32>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))
            }
        }
        _ => Err(ResourceError::operation(ResourceErrorKind::Invalid)),
    }
}

fn apply_manifest_update(existing: AppManifest, data: &Value) -> Result<AppManifest, ResourceError> {
    let display_name = match data.get("display_name") {
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(ResourceError::operation(ResourceErrorKind::Invalid));
            }
            trimmed.to_owned()
        }
        Some(_) => return Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        None => existing.display_name,
    };
    let admin_url = match data.get("admin_url") {
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || !kxed_livecell::url::is_safe_href(trimmed) {
                return Err(ResourceError::operation(ResourceErrorKind::Invalid));
            }
            trimmed.to_owned()
        }
        Some(_) => return Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        None => existing.admin_url,
    };
    let description = if data.get("description").is_some() {
        optional_trimmed(data, "description")
    } else {
        existing.description
    };
    let icon = if data.get("icon").is_some() {
        optional_trimmed(data, "icon")
    } else {
        existing.icon
    };
    let category = if data.get("category").is_some() {
        optional_trimmed(data, "category")
    } else {
        existing.category
    };
    let parent = if data.get("parent").is_some() {
        optional_trimmed(data, "parent")
    } else {
        existing.parent
    };
    let sort_order = parse_sort_order(data, existing.sort_order)?;
    Ok(AppManifest {
        app_slug: existing.app_slug,
        display_name,
        admin_url,
        description,
        icon,
        category,
        parent,
        sort_order,
        roles: existing.roles,
        permissions: existing.permissions,
    })
}

impl ResourceContract for IamAppsResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("iam-apps")
    }

    fn label() -> String {
        "IAM Application".to_owned()
    }

    fn plural_label() -> String {
        "IAM Applications".to_owned()
    }

    fn key_field() -> &'static str {
        "app_slug"
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("app_slug"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .column(TextColumn::make("app_slug").label("App Slug").nowrap())
            .column(TextColumn::make("display_name").label("Display Name"))
            .column(TextColumn::make("category").label("Category"))
            .column(TextColumn::make("parent").label("Parent Folder"))
            .column(NumberColumn::make("sort_order").label("Order"))
            .column(TextColumn::make("admin_url").label("Admin URL"))
            .column(NumberColumn::make("roles_count").label("Roles"))
            .column(NumberColumn::make("permissions_count").label("Permissions"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("display_name").label("Display Name").required())
            .component(TextInput::make("admin_url").label("Admin URL").required())
            .component(TextInput::make("category").label("Category"))
            .component(TextInput::make("parent").label("Parent Folder"))
            .component(TextInput::make("sort_order").label("Sort Order"))
            .component(TextInput::make("icon").label("Icon Name"))
            .component(Textarea::make("description").label("Description"))
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .entry(TextEntry::make("app_slug").label("App Slug").copyable())
            .entry(TextEntry::make("display_name").label("Display Name"))
            .entry(TextEntry::make("category").label("Category"))
            .entry(TextEntry::make("parent").label("Parent Folder"))
            .entry(NumberEntry::make("sort_order").label("Sort Order"))
            .entry(TextEntry::make("icon").label("Icon Name"))
            .entry(TextEntry::make("admin_url").label("Admin URL").copyable())
            .entry(TextEntry::make("description").label("Description"))
            .entry(NumberEntry::make("roles_count").label("Roles"))
            .entry(NumberEntry::make("permissions_count").label("Permissions"))
            .entry(TextEntry::make("roles").label("Role Dictionary"))
            .entry(TextEntry::make("permissions").label("Permission Dictionary"))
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
            Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View)
                .allow(ResourceOperation::Update)
                .allow(ResourceOperation::Delete))
        } else {
            Ok(ResourceAccess::none())
        }
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let mut apps = self.hub.registered_apps().await.map_err(iam_error)?;
        let search = query.search().trim();
        if !search.is_empty() {
            let needle = search.to_ascii_lowercase();
            apps.retain(|app| {
                app.app_slug.to_ascii_lowercase().contains(&needle)
                    || app.display_name.to_ascii_lowercase().contains(&needle)
                    || app.admin_url.to_ascii_lowercase().contains(&needle)
                    || app
                        .category
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(&needle))
                    || app
                        .parent
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(&needle))
                    || app
                        .description
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(&needle))
            });
        }
        let total = u64::try_from(apps.len()).unwrap_or(u64::MAX);
        let per_page = usize::try_from(query.per_page().max(1)).unwrap_or(usize::MAX);
        let offset = usize::try_from(query.page().saturating_sub(1))
            .unwrap_or(usize::MAX)
            .saturating_mul(per_page);
        let records = apps
            .into_iter()
            .skip(offset)
            .take(per_page)
            .map(|app| Record::new(app.app_slug.clone(), manifest_to_value(&app)));
        Ok(RecordPage::new(records).with_total(total))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let apps = self.hub.registered_apps().await.map_err(iam_error)?;
        apps.into_iter()
            .find(|app| &app.app_slug == id)
            .map(|app| manifest_to_value(&app))
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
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
        let existing = self
            .hub
            .registered_apps()
            .await
            .map_err(iam_error)?
            .into_iter()
            .find(|app| &app.app_slug == id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let updated = apply_manifest_update(existing, data)?;
        self.hub
            .register_app_local(updated)
            .await
            .map_err(iam_error)?;
        if let Some(mesh) = &self.mesh {
            self.hub
                .broadcast_all_invalidation(mesh, "app_manifest_updated")
                .await;
        }
        Ok(())
    }

    async fn delete(&self, viewer: &Viewer, id: &String) -> Result<(), ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let removed = self.hub.remove_app(id).await.map_err(iam_error)?;
        if removed {
            Ok(())
        } else {
            Err(ResourceError::operation(ResourceErrorKind::NotFound))
        }
    }
}
