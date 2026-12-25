//! 多租户管理页的表格、表单与详情呈现定义。

use crate::fly::account::{AccountTenant, MAX_ACCOUNT_NAME_CHARS};
use crate::fly::i18n::msg;
use crate::sdui::{Infolist, Rule, Schema, Table, TableState, TextColumn, TextEntry, TextInput};
use serde_json::{Value, json};

pub(super) fn value(tenant: &AccountTenant) -> Value {
    json!({
        "id": tenant.id,
        "name": tenant.name,
    })
}

fn name_field(name: &'static str, label: &'static str, hint: &'static str) -> TextInput {
    TextInput::make(name)
        .label(msg(label))
        .helper_text(msg(hint))
        .autocomplete("off")
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim()
}

pub(super) fn table(state: &TableState) -> Table {
    Table::make(state)
        .column(
            TextColumn::make("id")
                .label(msg("fly-tenants-id"))
                .nowrap()
                .sortable(),
        )
        .column(
            TextColumn::make("name")
                .label(msg("fly-tenants-name"))
                .sortable(),
        )
}

pub(super) fn form() -> Schema {
    Schema::new()
        .component(name_field("id", "fly-tenants-id", "fly-tenants-id-hint"))
        .component(name_field(
            "name",
            "fly-tenants-name",
            "fly-tenants-name-hint",
        ))
        .component(name_field(
            "username",
            "fly-tenants-first-member",
            "fly-tenants-first-member-hint",
        ))
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(TextEntry::make("id").label(msg("fly-tenants-id")))
        .entry(TextEntry::make("name").label(msg("fly-tenants-name")))
}
