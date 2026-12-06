use super::{encode_user_tenant_id, msg};
use crate::mesh::iam::store::UserRoleFilter;
use crate::mesh::iam::types::{IamRole, UserRoleAssignment, DEFAULT_TENANT_ID};
use kxed_livecell::fly::account::AccountService;
use kxed_livecell::fly::sdui::{
    ClosureCtx, Infolist, NumberColumn, NumberEntry, Schema, Select, SelectOption, Table,
    TableQuery, TableState, TextColumn, TextEntry, TextInput,
};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub(super) const USERS_META_KEY: &str = "_iam_users";
pub(super) const ROLES_META_KEY: &str = "_iam_roles";
pub(super) const SINGLE_TENANT_META_KEY: &str = "_iam_single_tenant";

/// 用户角色分配下拉框的可选用户条目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IamUserOption {
    pub user_id: String,
    pub label: String,
}

impl IamUserOption {
    pub fn new(user_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            label: label.into(),
        }
    }
}

pub(super) fn is_single_tenant(ctx: &ClosureCtx<'_>) -> bool {
    ctx.get(SINGLE_TENANT_META_KEY) == Some(&Value::Bool(true))
}

pub(super) fn user_select_options(ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let users: Vec<IamUserOption> = ctx
        .get(USERS_META_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    users
        .into_iter()
        .map(|u| SelectOption::new(u.user_id, u.label))
        .collect()
}

pub(super) fn role_select_options(ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let roles: Vec<IamRole> = ctx
        .get(ROLES_META_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    roles
        .into_iter()
        .map(|r| {
            let label = if r.name == r.slug {
                r.name
            } else {
                format!("{} ({})", r.name, r.slug)
            };
            SelectOption::new(r.id, label)
        })
        .collect()
}

pub(super) fn assignment_to_value(
    item: &UserRoleAssignment,
    user_labels: &HashMap<String, String>,
    single_tenant: bool,
) -> Value {
    let id = encode_user_tenant_id(&item.user_id, &item.tenant_id);
    let user_label = user_labels
        .get(&item.user_id)
        .cloned()
        .unwrap_or_else(|| item.user_id.clone());
    json!({
        "id": id,
        "user_id": item.user_id,
        "user_label": user_label,
        "tenant_id": item.tenant_id,
        "role_ids": item.role_ids,
        "roles_display": item.role_names.join(", "),
        "roles_count": item.role_ids.len(),
        SINGLE_TENANT_META_KEY: single_tenant,
    })
}

pub(super) fn parse_role_ids(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::trim))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::String(raw)) => raw
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn user_roles_table(state: &TableState, single_tenant: bool) -> Table {
    let mut table = Table::make(state).searchable().column(
        TextColumn::make("user_label")
            .label(msg("fly-iam-user"))
            .nowrap(),
    );
    if !single_tenant {
        table = table.column(
            TextColumn::make("tenant_id")
                .label(msg("fly-iam-tenant-id"))
                .nowrap(),
        );
    }
    table
        .column(TextColumn::make("roles_display").label(msg("fly-iam-assigned-roles")))
        .column(NumberColumn::make("roles_count").label(msg("fly-iam-roles-count")))
}

pub(super) fn default_user_roles_form() -> Schema {
    Schema::new()
        .component(
            TextInput::make("user_id")
                .label(msg("fly-iam-user-id"))
                .required(),
        )
        .component(
            TextInput::make("tenant_id")
                .label(msg("fly-iam-tenant-id"))
                .visible(|ctx: &ClosureCtx<'_>| !is_single_tenant(ctx))
                .required_if(|ctx: &ClosureCtx<'_>| !is_single_tenant(ctx)),
        )
        .component(
            Select::make("role_ids")
                .label(msg("fly-iam-assigned-roles"))
                .multiple()
                .searchable()
                .options_with(role_select_options),
        )
}

pub(super) fn build_user_roles_form(
    has_user_source: bool,
    single_tenant: bool,
    is_edit: bool,
) -> Schema {
    let mut schema = Schema::new();
    if has_user_source {
        schema = schema.component(
            Select::make("user_id")
                .label(msg("fly-iam-user"))
                .searchable()
                .options_with(user_select_options)
                .disabled_if(is_edit)
                .required(),
        );
    } else {
        schema = schema.component(
            TextInput::make("user_id")
                .label(msg("fly-iam-user-id"))
                .disabled_if(is_edit)
                .required(),
        );
    }
    if !single_tenant {
        schema = schema.component(
            TextInput::make("tenant_id")
                .label(msg("fly-iam-tenant-id"))
                .disabled_if(is_edit)
                .required(),
        );
    }
    schema.component(
        Select::make("role_ids")
            .label(msg("fly-iam-assigned-roles"))
            .multiple()
            .searchable()
            .options_with(role_select_options),
    )
}

pub(super) fn user_roles_infolist(record: &Value) -> Infolist {
    let mut list = Infolist::make(record.clone())
        .columns(1u8)
        .columns_sm(2u8)
        .entry(TextEntry::make("user_label").label(msg("fly-iam-user")))
        .entry(
            TextEntry::make("user_id")
                .label(msg("fly-iam-user-id"))
                .copyable(),
        );
    if record.get(SINGLE_TENANT_META_KEY) != Some(&Value::Bool(true)) {
        list = list.entry(
            TextEntry::make("tenant_id")
                .label(msg("fly-iam-tenant-id"))
                .copyable(),
        );
    }
    list.entry(TextEntry::make("roles_display").label(msg("fly-iam-assigned-roles")))
        .entry(NumberEntry::make("roles_count").label(msg("fly-iam-roles-count")))
}

pub(super) async fn load_account_options<S: AccountService>(
    service: Arc<S>,
) -> Result<Vec<IamUserOption>, ResourceError> {
    let Some(admin) = service.admin_ref() else {
        return Ok(Vec::new());
    };
    let users = admin
        .list_users(None, 500)
        .await
        .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
    Ok(users
        .into_iter()
        .map(|rec| {
            let uid = rec.id.to_string();
            let label = if rec.display_name.trim().is_empty() || rec.display_name == rec.username {
                format!("{} (#{})", rec.username, rec.id)
            } else {
                format!("{} ({} · #{})", rec.display_name, rec.username, rec.id)
            };
            IamUserOption::new(uid, label)
        })
        .collect())
}

pub(super) fn populate_user_roles_form_meta(
    form: &mut Value,
    single_tenant: bool,
    roles: Vec<IamRole>,
    users: Vec<IamUserOption>,
) {
    if let Value::Object(map) = form {
        map.insert(
            SINGLE_TENANT_META_KEY.to_owned(),
            Value::Bool(single_tenant),
        );
        map.insert(
            ROLES_META_KEY.to_owned(),
            serde_json::to_value(roles).unwrap_or_default(),
        );
        map.insert(
            USERS_META_KEY.to_owned(),
            serde_json::to_value(users).unwrap_or_default(),
        );
        if single_tenant && !map.contains_key("tenant_id") {
            map.insert(
                "tenant_id".to_owned(),
                Value::String(DEFAULT_TENANT_ID.to_owned()),
            );
        }
    }
}

pub(super) fn build_user_role_filter(query: &TableQuery, single_tenant: bool) -> UserRoleFilter {
    let f = |k: &str| {
        query
            .filters()
            .get(k)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let search = query.search().trim();
    UserRoleFilter {
        user_id: f("user_id"),
        tenant_id: if single_tenant {
            Some(DEFAULT_TENANT_ID.to_owned())
        } else {
            f("tenant_id")
        },
        role_id: f("role_id"),
        search: (!search.is_empty()).then(|| search.to_owned()),
    }
}

pub(super) fn roles_to_assignment_value(
    user_id: String,
    tenant_id: String,
    roles: &[IamRole],
    user_labels: &HashMap<String, String>,
    single_tenant: bool,
) -> Value {
    let assignment = UserRoleAssignment {
        user_id,
        tenant_id,
        role_ids: roles.iter().map(|r| r.id.clone()).collect(),
        role_slugs: roles.iter().map(|r| r.slug.clone()).collect(),
        role_names: roles.iter().map(|r| r.name.clone()).collect(),
    };
    assignment_to_value(&assignment, user_labels, single_tenant)
}

pub(super) fn required_trimmed(data: &Value, key: &str) -> Result<String, ResourceError> {
    data.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid))
}
