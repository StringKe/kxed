use super::msg;
use crate::mesh::iam::types::{AppManifest, IamRole};
use kxed_livecell::fly::i18n::builtin;
use kxed_livecell::fly::sdui::{
    BadgeColumn, CheckboxGroup, CheckboxList, CheckboxOption, ClosureCtx, Color, Infolist,
    NumberColumn, NumberEntry, Schema, Table, TableState, TextColumn, TextEntry, TextInput,
    Textarea, Toggle,
};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) const APPS_META_KEY: &str = "_iam_apps";

pub(super) fn role_to_value(role: &IamRole) -> Value {
    json!({
        "id": role.id,
        "slug": role.slug,
        "name": role.name,
        "description": role.description.clone().unwrap_or_default(),
        "is_super_admin": role.is_super_admin,
        "permissions": role.permissions,
        "permissions_text": role.permissions.join(", "),
        "permissions_count": role.permissions.len(),
        "version": role.version,
    })
}

fn super_admin_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("is_super_admin") {
        Some(Value::Bool(true)) => "fly-iam-role-super-admin-yes",
        _ => "fly-iam-role-super-admin-no",
    };
    builtin().text(ctx, key)
}

pub(super) fn build_permission_groups(ctx: &ClosureCtx<'_>) -> Vec<CheckboxGroup> {
    let apps: Vec<AppManifest> = ctx
        .get(APPS_META_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let all_in_app_label = builtin().text(ctx, "fly-iam-role-app-all-permissions");
    let mut covered = BTreeSet::new();
    let mut groups = Vec::with_capacity(apps.len() + 1);

    for app in apps {
        let mut options = Vec::with_capacity(app.permissions.len() + 1);
        let wildcard_key = format!("{}:*", app.app_slug);
        covered.insert(wildcard_key.clone());
        options.push(
            CheckboxOption::new(wildcard_key.clone(), all_in_app_label.clone())
                .description(wildcard_key),
        );
        for spec in app.permissions {
            covered.insert(spec.key.clone());
            let desc = match spec.description {
                Some(d) if !d.trim().is_empty() => format!("{} ({})", spec.key, d),
                _ => spec.key.clone(),
            };
            options.push(CheckboxOption::new(spec.key, spec.label).description(desc));
        }
        let heading = format!("{} ({})", app.display_name, app.app_slug);
        let mut group = CheckboxGroup::new(heading, options);
        if let Some(desc) = app.description.filter(|d| !d.trim().is_empty()) {
            group = group.description(desc);
        }
        groups.push(group);
    }

    let current_perms: Vec<String> = ctx
        .get("permissions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let extras: Vec<CheckboxOption> = current_perms
        .into_iter()
        .filter(|perm| !covered.contains(perm))
        .map(|perm| CheckboxOption::new(perm.clone(), perm))
        .collect();
    if !extras.is_empty() {
        let other_heading = builtin().text(ctx, "fly-iam-role-other-permissions");
        groups.push(CheckboxGroup::new(other_heading, extras));
    }

    groups
}

pub(super) fn parse_role_input(
    data: &Value,
    existing_id: Option<&str>,
) -> Result<IamRole, ResourceError> {
    let required = |key: &str| -> Result<String, ResourceError> {
        data.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid))
    };
    let slug = required("slug")?;
    let name = required("name")?;
    let description = data
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let is_super_admin = match data.get("is_super_admin") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim(), "true" | "1" | "yes" | "on"),
        Some(Value::Number(n)) => n.as_i64().is_some_and(|v| v != 0),
        _ => false,
    };
    let permissions = match data.get("permissions") {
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
    };

    let mut role = IamRole::new(slug, name)
        .with_super_admin(is_super_admin)
        .with_permissions(permissions);
    if let Some(id) = existing_id {
        role = role.with_id(id);
    }
    if let Some(desc) = description {
        role = role.with_description(desc);
    }
    Ok(role)
}

pub(super) fn roles_table(state: &TableState) -> Table {
    let super_col = BadgeColumn::make("is_super_admin")
        .label(msg("fly-iam-role-super-admin"))
        .format_state_using(super_admin_text)
        .color_for("true", Color::Danger)
        .color_for("false", Color::Gray);
    Table::make(state)
        .searchable()
        .column(
            TextColumn::make("name")
                .label(msg("fly-iam-role-name"))
                .nowrap(),
        )
        .column(
            TextColumn::make("slug")
                .label(msg("fly-iam-role-slug"))
                .nowrap(),
        )
        .column(super_col)
        .column(
            NumberColumn::make("permissions_count").label(msg("fly-iam-role-permissions-count")),
        )
        .column(NumberColumn::make("version").label(msg("fly-iam-role-version")))
        .column(TextColumn::make("description").label(msg("fly-iam-role-description")))
}

pub(super) fn roles_form() -> Schema {
    Schema::new()
        .component(
            TextInput::make("slug")
                .label(msg("fly-iam-role-slug"))
                .required(),
        )
        .component(
            TextInput::make("name")
                .label(msg("fly-iam-role-name"))
                .required(),
        )
        .component(Textarea::make("description").label(msg("fly-iam-role-description")))
        .component(Toggle::make("is_super_admin").label(msg("fly-iam-role-super-admin")))
        .component(
            CheckboxList::make("permissions")
                .label(msg("fly-iam-role-permissions"))
                .groups_with(build_permission_groups)
                .bulk_toggleable()
                .searchable()
                .columns(2u16),
        )
}

pub(super) fn roles_infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .columns(1u8)
        .columns_sm(2u8)
        .entry(TextEntry::make("name").label(msg("fly-iam-role-name")))
        .entry(
            TextEntry::make("slug")
                .label(msg("fly-iam-role-slug"))
                .copyable(),
        )
        .entry(
            TextEntry::make("is_super_admin")
                .label(msg("fly-iam-role-super-admin"))
                .format_state_using(super_admin_text)
                .badge(),
        )
        .entry(NumberEntry::make("permissions_count").label(msg("fly-iam-role-permissions-count")))
        .entry(NumberEntry::make("version").label(msg("fly-iam-role-version")))
        .entry(TextEntry::make("description").label(msg("fly-iam-role-description")))
        .entry(TextEntry::make("permissions_text").label(msg("fly-iam-role-permissions")))
}
