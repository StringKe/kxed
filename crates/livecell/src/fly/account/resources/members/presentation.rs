//! 成员页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `MembersResource` 委托 `kxed_core::auth::Authorizer` 判定。

use super::super::{
    id_column, id_entry, status_column, status_entry, username_column, username_entry,
};
use crate::fly::account::{MemberRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::fly::i18n::msg;
use crate::fly::{ActionScope, ResourceAction};
use crate::sdui::{
    BadgeColumn, Color, Infolist, Modal, Rule, Schema, Table, TableState, Text, TextColumn,
    TextEntry, TextInput,
};
use serde_json::{json, Value};

pub(super) const CHANGE_ROLE: &str = "change_role";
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

pub(super) fn role_field() -> TextInput {
    TextInput::make("role")
        .label(msg("fly-members-role"))
        .placeholder(msg("fly-members-role-placeholder"))
        .helper_text(msg("fly-members-role-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim()
}

pub(super) fn table(state: &TableState) -> Table {
    let role = BadgeColumn::make("role").label(msg("fly-members-role"));
    Table::make(state)
        .column(id_column())
        .column(username_column())
        .column(TextColumn::make("display_name").label(msg("fly-users-display-name")))
        .column(role)
        .column(status_column())
}

/// 新建就是把已有账户加进本租户，这里只认用户名与角色名。
pub(super) fn form() -> Schema {
    let username = TextInput::make("username")
        .label(msg("fly-users-username"))
        .helper_text(msg("fly-members-username-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    Schema::new().component(username).component(role_field())
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(id_entry())
        .entry(username_entry())
        .entry(TextEntry::make("display_name").label(msg("fly-users-display-name")))
        .entry(
            TextEntry::make("role")
                .label(msg("fly-members-role"))
                .badge(),
        )
        .entry(status_entry())
}

pub(super) fn actions() -> Vec<ResourceAction> {
    let change = Modal::make(msg("fly-members-change-role-heading"))
        .description(msg("fly-members-change-role-description"))
        .schema([role_field()])
        .submit_label(msg("fly-members-change-role"));
    vec![
        ResourceAction::new(CHANGE_ROLE, ActionScope::Record)
            .configure(|action| action.label(msg("fly-members-change-role")).modal(change))
            .success_notification(Text::msg("fly-members-change-role-done")),
        ResourceAction::new(REMOVE, ActionScope::Record)
            .configure(|action| {
                action
                    .label(msg("fly-members-remove"))
                    .color(Color::Danger)
                    .requires_confirmation()
                    .modal_heading(msg("fly-members-remove-heading"))
                    .modal_description(msg("fly-members-remove-description"))
                    .modal_submit_label(msg("fly-members-remove"))
            })
            .success_notification(Text::msg("fly-members-remove-done")),
    ]
}
