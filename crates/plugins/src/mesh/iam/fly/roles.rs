use super::roles_ui::{
    parse_role_input, role_to_value, roles_form, roles_infolist, roles_table, APPS_META_KEY,
};
use super::{broadcast_mesh, iam_error, text, BroadcastCheck, OperatorCheck};
use crate::mesh::client::MeshClient;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::store::RoleFilter;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    cell_text, icons, Html, Infolist, MountReason, PageLanguage, Record, RecordPage, Schema, Table,
    TableQuery, TableState, Viewer,
};
use kxed_livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes,
};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// 跨应用统一 RBAC 一等角色管理资源（「角色管理」）：
/// 新建/编辑时按已注册应用分组展示权限，支持按应用一键全选/取消全选与搜索过滤；
/// 改权与删角色自动计算受影响用户并向在线子站扇出 `iam.invalidate`。
#[derive(Clone)]
pub struct IamRolesResource {
    hub: MeshIamHub,
    mesh: MeshClient,
    gate: OperatorCheck,
    broadcast_check: Option<BroadcastCheck>,
}

impl IamRolesResource {
    /// 构造角色管理资源；仅对 `operators` 登记的运维开放全量 CRUD。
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
            broadcast_check: None,
        })
    }

    /// 配置动态广播开关钩子：返回 `true`（默认）时变更落库并向在线子站扇出 `iam.invalidate`，返回 `false` 时仅落库不广播。
    #[must_use]
    pub fn with_broadcast_check<F>(mut self, check: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.broadcast_check = Some(Arc::new(check));
        self
    }

    fn mesh_for_broadcast(&self) -> Option<&MeshClient> {
        broadcast_mesh(&self.mesh, self.broadcast_check.as_ref())
    }
}

impl ResourceContract for IamRolesResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("iam-roles")
    }

    fn label() -> String {
        "Role".to_owned()
    }

    fn plural_label() -> String {
        "Roles".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-iam-role-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-iam-roles-label")
    }

    fn icon() -> Option<Html> {
        Some(icons::shield_check())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        let name = cell_text(record.get("name"));
        if name.is_empty() {
            cell_text(record.get("slug"))
        } else {
            name
        }
    }

    fn table(state: &TableState) -> Table {
        roles_table(state)
    }

    fn form() -> Schema {
        roles_form()
    }

    fn infolist(record: &Value) -> Infolist {
        roles_infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        mut form: Value,
    ) -> Result<Value, ResourceError> {
        let apps = self.hub.registered_apps().await.map_err(iam_error)?;
        if let Value::Object(map) = &mut form {
            map.insert(
                APPS_META_KEY.to_owned(),
                serde_json::to_value(apps).unwrap_or(Value::Array(Vec::new())),
            );
        }
        Ok(form)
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
        let search = query.search().trim();
        let filter = RoleFilter {
            search: (!search.is_empty()).then(|| search.to_owned()),
            is_super_admin: None,
        };
        let per_page = query.per_page().max(1);
        let offset = u64::from(query.page().saturating_sub(1)).saturating_mul(u64::from(per_page));
        let page = self
            .hub
            .list_roles(filter, offset, u64::from(per_page))
            .await
            .map_err(iam_error)?;
        let records = page
            .items
            .iter()
            .map(|role| Record::new(role.id.clone(), role_to_value(role)));
        Ok(RecordPage::new(records).with_total(page.total))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        self.hub
            .get_role(id)
            .await
            .map_err(iam_error)?
            .map(|role| role_to_value(&role))
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<String, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let role = parse_role_input(data, None)?;
        let saved = self
            .hub
            .upsert_role(self.mesh_for_broadcast(), role)
            .await
            .map_err(iam_error)?;
        Ok(saved.id)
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
        if self.hub.get_role(id).await.map_err(iam_error)?.is_none() {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        let role = parse_role_input(data, Some(id))?;
        let _ = self
            .hub
            .upsert_role(self.mesh_for_broadcast(), role)
            .await
            .map_err(iam_error)?;
        Ok(())
    }

    async fn delete(&self, viewer: &Viewer, id: &String) -> Result<(), ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let removed = self
            .hub
            .delete_role(self.mesh_for_broadcast(), id)
            .await
            .map_err(iam_error)?;
        if removed {
            Ok(())
        } else {
            Err(ResourceError::operation(ResourceErrorKind::NotFound))
        }
    }
}
