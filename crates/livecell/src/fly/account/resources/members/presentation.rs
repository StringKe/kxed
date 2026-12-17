//! 成员页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `MembersResource` 委托 `kxed_core::auth::Authorizer` 判定。

use super::super::{
    id_column, id_entry, status_column, status_entry, username_column, username_entry,
};
use super::MemberRoleOptions;
use crate::fly::account::{MemberRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::fly::i18n::msg;
use crate::fly::{ActionScope, ResourceAction};
use crate::sdui::{
    cell_text, ActionSelectColumn, BadgeColumn, ClosureCtx, Color, Infolist, Modal, Rule, Schema,
    Select, SelectOption, Table, TableState, Text, TextColumn, TextEntry, TextInput, Variant,
};
use serde_json::{json, Value};

pub(super) const CHANGE_ROLE: &str = "change_role";
pub(super) const SET_ROLE: &str = "set_role";
pub(super) const REMOVE: &str = "remove";

/// 列表与详情同一份字段；`you` 标出调用者自己那一行。
pub(super) fn value(member: &MemberRecord, actor: i64) -> Value {
    json!({
        "id": member.account.id.to_string(),
        "username": member.account.identifier,
        "display_name": member.account.display_name,
        "role": member.role,
        "disabled": member.account.disabled,
        "you": member.account.id == actor,
    })
}

fn role_options<R: MemberRoleOptions>() -> impl Iterator<Item = SelectOption> {
    R::OPTIONS
        .iter()
        .map(|(name, label)| SelectOption::new(*name, crate::fly::i18n::label_closure(label)))
}

fn role_field<R: MemberRoleOptions>(form: Schema) -> Schema {
    if !R::OPTIONS.is_empty() {
        return form.component(
            Select::make("role")
                .label(msg("fly-members-role"))
                .placeholder(msg("fly-members-role-placeholder"))
                .helper_text(msg("fly-members-role-hint"))
                .options(role_options::<R>())
                .rule(Rule::required())
                .rule(Rule::in_values(R::OPTIONS.iter().map(|(name, _)| *name))),
        );
    }
    form.component(
        TextInput::make("role")
            .label(msg("fly-members-role"))
            .placeholder(msg("fly-members-role-placeholder"))
            .helper_text(msg("fly-members-role-hint"))
            .rule(Rule::required())
            .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
            .trim(),
    )
}

fn role_text<R: MemberRoleOptions>(ctx: &ClosureCtx<'_>) -> String {
    let role = cell_text(ctx.get("role"));
    R::OPTIONS
        .iter()
        .find(|(name, _)| *name == role)
        .map(|(_, label)| crate::fly::i18n::label(ctx, label))
        .unwrap_or(role)
}

pub(super) fn table<R: MemberRoleOptions>(state: &TableState) -> Table {
    let mut table = Table::make(state)
        .column(id_column())
        .column(username_column())
        .column(TextColumn::make("display_name").label(msg("fly-users-display-name")));
    if !R::OPTIONS.is_empty() {
        table = table.column(
            ActionSelectColumn::make("role")
                .label(msg("fly-members-role"))
                .options(role_options::<R>())
                .action(SET_ROLE)
                .sortable(),
        );
    } else {
        table = table.column(
            BadgeColumn::make("role")
                .label(msg("fly-members-role"))
                .format_state_using(role_text::<R>)
                .sortable(),
        );
    }
    table.column(status_column())
}

/// 新建就是把已有账户加进本租户，这里只认用户名与角色名。
pub(super) fn form<R: MemberRoleOptions>() -> Schema {
    let username = TextInput::make("username")
        .label(msg("fly-users-username"))
        .helper_text(msg("fly-members-username-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    role_field::<R>(Schema::new().component(username))
}

pub(super) fn infolist<R: MemberRoleOptions>(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(id_entry())
        .entry(username_entry())
        .entry(TextEntry::make("display_name").label(msg("fly-users-display-name")))
        .entry(
            TextEntry::make("role")
                .label(msg("fly-members-role"))
                .format_state_using(role_text::<R>)
                .badge(),
        )
        .entry(status_entry())
}

pub(super) fn actions<R: MemberRoleOptions>() -> Vec<ResourceAction> {
    let change = Modal::make(msg("fly-members-change-role-heading"))
        .description(msg("fly-members-change-role-description"))
        .schema(role_field::<R>(Schema::new()))
        .submit_label(msg("fly-members-change-role"));
    let mut change_role = ResourceAction::new(CHANGE_ROLE, ActionScope::Record)
        .configure(|action| action.label(msg("fly-members-change-role")).modal(change))
        .success_notification(Text::msg("fly-members-change-role-done"));
    let remove = ResourceAction::new(REMOVE, ActionScope::Record)
        .configure(|action| {
            action
                .label(msg("fly-members-remove"))
                .variant(Variant::Filled)
                .color(Color::Warning)
        })
        .popconfirm(msg("fly-members-remove-heading"))
        .confirm_description(msg("fly-members-remove-description"))
        .confirm_color(Color::Warning)
        .confirm_label(msg("fly-members-remove"))
        .success_notification(Text::msg("fly-members-remove-done"));
    if !R::OPTIONS.is_empty() {
        change_role = change_role.column_only();
        return vec![
            change_role,
            ResourceAction::new(SET_ROLE, ActionScope::Record)
                .value_field("role")
                .column_only()
                .success_notification(Text::msg("fly-members-change-role-done")),
            remove,
        ];
    }
    vec![change_role, remove]
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod presentation_tests;
