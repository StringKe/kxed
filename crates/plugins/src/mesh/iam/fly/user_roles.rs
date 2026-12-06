use super::user_roles_ui::{
    assignment_to_value, build_user_roles_form, default_user_roles_form, load_account_options,
    parse_role_ids, required_trimmed, user_roles_infolist, user_roles_table, ROLES_META_KEY,
    SINGLE_TENANT_META_KEY, USERS_META_KEY,
};
use super::{decode_user_tenant_id, encode_user_tenant_id, iam_error, text, OperatorCheck};
use crate::mesh::client::MeshClient;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::store::{RoleFilter, UserRoleFilter};
use crate::mesh::iam::types::{UserRoleAssignment, DEFAULT_TENANT_ID};
use kxed_livecell::fly::account::{AccountService, Operators, OperatorsError, Tenancy};
use kxed_livecell::fly::sdui::{
    cell_text, icons, ComponentFuture, Html, Infolist, MountReason, PageLanguage, Record,
    RecordPage, Schema, Table, TableQuery, TableState, Viewer,
};
use kxed_livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub use super::user_roles_ui::IamUserOption;

type UserSource = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Vec<IamUserOption>, ResourceError>>
        + Send
        + Sync,
>;

/// 跨应用统一 RBAC 用户角色分配资源（「用户角色分配」）：
/// 支持注入真实用户下拉选项源（告别手填 `user_id`）、多选角色、单租户模式彻底隐藏 `tenant_id`。
#[derive(Clone)]
pub struct IamUserRolesResource {
    hub: MeshIamHub,
    mesh: MeshClient,
    gate: OperatorCheck,
    tenancy: Tenancy,
    user_source: Option<UserSource>,
}

impl IamUserRolesResource {
    /// 构造用户角色分配资源；仅对 `operators` 登记的运维开放全量 CRUD，默认单组织模式（`Tenancy::Single`）。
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
            tenancy: Tenancy::Single,
            user_source: None,
        })
    }

    /// 设置租户模式（可传 `accounts.tenancy_mode()`）：`Single` 下隐藏 `tenant_id` 并自动使用 `"default"`，`Multi` 下展示并要求填写 `tenant_id`。
    #[must_use]
    pub fn tenancy(mut self, tenancy: Tenancy) -> Self {
        self.tenancy = tenancy;
        self
    }

    /// 注入自定义用户下拉选项源，表单中以下拉选择真实用户替代手填 `user_id`。
    #[must_use]
    pub fn with_user_source<F, Fut>(mut self, source: F) -> Self
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<IamUserOption>, ResourceError>> + Send + 'static,
    {
        self.user_source = Some(Arc::new(move |viewer| Box::pin(source(viewer))));
        self
    }

    /// 直接绑定 [`AccountService`] 作为用户选项源（自动拉取账户列表并展示用户名与 ID）。
    #[must_use]
    pub fn with_account_service<S: AccountService>(self, service: Arc<S>) -> Self {
        self.with_user_source(move |_viewer| load_account_options(Arc::clone(&service)))
    }

    async fn load_user_labels(
        &self,
        viewer: &Viewer,
    ) -> Result<HashMap<String, String>, ResourceError> {
        let Some(source) = &self.user_source else {
            return Ok(HashMap::new());
        };
        let options = source(viewer.clone()).await?;
        Ok(options
            .into_iter()
            .map(|opt| (opt.user_id, opt.label))
            .collect())
    }
}

impl ResourceContract for IamUserRolesResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("iam-user-roles")
    }

    fn label() -> String {
        "User Role Assignment".to_owned()
    }

    fn plural_label() -> String {
        "User Role Assignments".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-iam-user-role-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-iam-user-roles-label")
    }

    fn icon() -> Option<Html> {
        Some(icons::users())
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        let label = cell_text(record.get("user_label"));
        if label.is_empty() {
            cell_text(record.get("user_id"))
        } else {
            label
        }
    }

    fn table(state: &TableState) -> Table {
        user_roles_table(state, false)
    }

    fn table_for(&self, state: &TableState) -> Table {
        user_roles_table(state, self.tenancy.is_single())
    }

    fn form() -> Schema {
        default_user_roles_form()
    }

    fn create_form(&self) -> Schema {
        build_user_roles_form(self.user_source.is_some(), self.tenancy.is_single(), false)
    }

    fn edit_form(&self) -> Schema {
        build_user_roles_form(self.user_source.is_some(), self.tenancy.is_single(), true)
    }

    fn infolist(record: &Value) -> Infolist {
        user_roles_infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn blank_form(&self) -> Value {
        if self.tenancy.is_single() {
            json!({ "tenant_id": DEFAULT_TENANT_ID, "role_ids": [], SINGLE_TENANT_META_KEY: true })
        } else {
            json!({ "role_ids": [], SINGLE_TENANT_META_KEY: false })
        }
    }

    async fn mount_form(
        &self,
        viewer: &Viewer,
        _reason: MountReason,
        mut form: Value,
    ) -> Result<Value, ResourceError> {
        let roles = self
            .hub
            .list_roles(RoleFilter::default(), 0, 1000)
            .await
            .map_err(iam_error)?
            .items;
        let users = match &self.user_source {
            Some(source) => source(viewer.clone()).await?,
            None => Vec::new(),
        };
        if let Value::Object(map) = &mut form {
            let single = self.tenancy.is_single();
            map.insert(SINGLE_TENANT_META_KEY.to_owned(), Value::Bool(single));
            map.insert(ROLES_META_KEY.to_owned(), serde_json::to_value(roles).unwrap_or_default());
            map.insert(USERS_META_KEY.to_owned(), serde_json::to_value(users).unwrap_or_default());
            if single && !map.contains_key("tenant_id") {
                map.insert("tenant_id".to_owned(), Value::String(DEFAULT_TENANT_ID.to_owned()));
            }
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
        let filter_str = |k: &str| query.filters().get(k).and_then(Value::as_str).map(str::to_owned);
        let search = query.search().trim();
        let tenant_id = if self.tenancy.is_single() { Some(DEFAULT_TENANT_ID.to_owned()) } else { filter_str("tenant_id") };
        let filter = UserRoleFilter {
            user_id: filter_str("user_id"),
            tenant_id,
            role_id: filter_str("role_id"),
            search: (!search.is_empty()).then(|| search.to_owned()),
        };
        let per_page = query.per_page().max(1);
        let offset = u64::from(query.page().saturating_sub(1)).saturating_mul(u64::from(per_page));
        let page = self
            .hub
            .list_user_role_bindings(filter, offset, u64::from(per_page))
            .await
            .map_err(iam_error)?;
        let user_labels = self.load_user_labels(viewer).await?;
        let records = page.items.iter().map(|item| {
            let value = assignment_to_value(item, &user_labels, self.tenancy.is_single());
            let id = cell_text(value.get("id"));
            Record::new(id, value)
        });
        Ok(RecordPage::new(records).with_total(page.total))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let (user_id, tenant_id) = decode_user_tenant_id(id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let roles = self
            .hub
            .list_user_roles_in_tenant(&user_id, &tenant_id)
            .await
            .map_err(iam_error)?;
        if roles.is_empty() {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        let user_labels = self.load_user_labels(viewer).await?;
        let assignment = UserRoleAssignment {
            user_id,
            tenant_id,
            role_ids: roles.iter().map(|r| r.id.clone()).collect(),
            role_slugs: roles.iter().map(|r| r.slug.clone()).collect(),
            role_names: roles.iter().map(|r| r.name.clone()).collect(),
        };
        Ok(assignment_to_value(
            &assignment,
            &user_labels,
            self.tenancy.is_single(),
        ))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<String, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let user_id = required_trimmed(data, "user_id")?;
        let tenant_id = if self.tenancy.is_single() {
            DEFAULT_TENANT_ID.to_owned()
        } else {
            required_trimmed(data, "tenant_id")?
        };
        let role_ids = parse_role_ids(data.get("role_ids"));
        let _ = self
            .hub
            .set_user_roles_in_tenant(Some(&self.mesh), &user_id, &tenant_id, &role_ids)
            .await
            .map_err(iam_error)?;
        Ok(encode_user_tenant_id(&user_id, &tenant_id))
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
        let (user_id, tenant_id) = decode_user_tenant_id(id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let effective_tenant = if self.tenancy.is_single() {
            DEFAULT_TENANT_ID
        } else {
            tenant_id.as_str()
        };
        let role_ids = parse_role_ids(data.get("role_ids"));
        let _ = self
            .hub
            .set_user_roles_in_tenant(Some(&self.mesh), &user_id, effective_tenant, &role_ids)
            .await
            .map_err(iam_error)?;
        Ok(())
    }

    async fn delete(&self, viewer: &Viewer, id: &String) -> Result<(), ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let (user_id, tenant_id) = decode_user_tenant_id(id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        let existing = self
            .hub
            .list_user_roles_in_tenant(&user_id, &tenant_id)
            .await
            .map_err(iam_error)?;
        if existing.is_empty() {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        let _ = self
            .hub
            .set_user_roles_in_tenant(Some(&self.mesh), &user_id, &tenant_id, &[])
            .await
            .map_err(iam_error)?;
        Ok(())
    }
}
