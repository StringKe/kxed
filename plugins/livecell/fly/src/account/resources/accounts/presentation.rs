//! 用户管理页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `AccountsResource` 按调用者重新判定。

use super::super::{
    current_password_field, status_column, status_entry, username_column, username_entry,
};
use crate::account::{AccountRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::i18n::{builtin, msg};
use crate::{ActionScope, ResourceAction};
use kxed_livecell_sdui::{
    BadgeColumn, ClosureCtx, Color, Infolist, Modal, Rule, Schema, Table, TableState, TextColumn,
    TextEntry, TextInput,
};
use serde_json::{json, Value};

pub(super) const DISABLE: &str = "disable";
pub(super) const ENABLE: &str = "enable";
pub(super) const RESET_PASSWORD: &str = "reset_password";
pub(super) const RESET_TWO_FACTOR: &str = "reset_two_factor";
pub(super) const DELETE: &str = "delete";
pub(super) const PROVISION: &str = "provision_tenant";

/// 这几个动作接管或清掉别人的账户，执行前核对调用者自己的密码。
pub(super) const CONFIRMED: [&str; 4] = [DISABLE, RESET_PASSWORD, RESET_TWO_FACTOR, DELETE];

/// 记录投影只有页面要显示的字段；密码哈希、安全戳与密钥不在 `AccountRecord` 里，也就进不了 store。`you` 标出调用者自己那一行。
pub(super) fn value(account: &AccountRecord, caller: i64) -> Value {
    json!({
        "id": account.id,
        "username": account.username,
        "display_name": account.display_name,
        "disabled": account.disabled,
        "totp_enabled": account.totp_enabled,
        "you": account.id == caller,
    })
}

fn two_factor_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("totp_enabled") {
        Some(Value::Bool(true)) => "fly-accounts-two-factor-on",
        _ => "fly-accounts-two-factor-off",
    };
    builtin().text(ctx, key)
}

fn password_field(label: &'static str) -> TextInput {
    TextInput::make("password")
        .label(msg(label))
        .helper_text(msg("fly-accounts-password-hint"))
        .password()
        .revealable()
        .autocomplete("new-password")
        .rule(Rule::required())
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
    let two_factor = BadgeColumn::make("totp_enabled")
        .label(msg("fly-accounts-two-factor"))
        .format_state_using(two_factor_text)
        .color_for("true", Color::Success);
    Table::make(state)
        .column(username_column())
        .column(TextColumn::make("display_name").label(msg("fly-accounts-display-name")))
        .column(status_column())
        .column(two_factor)
        .searchable()
        .search_placeholder(msg("fly-accounts-search"))
}

pub(super) fn form() -> Schema {
    let display_name = TextInput::make("display_name")
        .label(msg("fly-accounts-display-name"))
        .helper_text(msg("fly-accounts-display-name-hint"))
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    Schema::new()
        .component(name_field(
            "username",
            "fly-accounts-username",
            "fly-accounts-username-hint",
        ))
        .component(display_name)
        .component(password_field("fly-accounts-password"))
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(username_entry())
        .entry(TextEntry::make("display_name").label(msg("fly-accounts-display-name")))
        .entry(status_entry())
        .entry(
            TextEntry::make("totp_enabled")
                .label(msg("fly-accounts-two-factor"))
                .format_state_using(two_factor_text)
                .badge(),
        )
}

/// 弹窗标题、说明与提交按钮同一组文案 key 前缀；提交按钮文字与行内按钮相同，用户确认的就是看到的那个操作。
fn record_action(name: &str, key: &'static str, color: Color, modal: Modal) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record)
        .configure(|action| action.label(msg(key)).color(color).modal(modal))
}

fn modal(heading: &'static str, description: &'static str, submit: &'static str) -> Modal {
    Modal::make(msg(heading))
        .description(msg(description))
        .submit_label(msg(submit))
}

pub(super) fn actions() -> Vec<ResourceAction> {
    let disable = modal(
        "fly-accounts-disable-heading",
        "fly-accounts-disable-description",
        "fly-accounts-disable",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let reset = modal(
        "fly-accounts-reset-password-heading",
        "fly-accounts-reset-password-description",
        "fly-accounts-reset-password",
    )
    .schema((
        password_field("fly-accounts-new-password"),
        current_password_field(),
    ));
    let two_factor = modal(
        "fly-accounts-reset-two-factor-heading",
        "fly-accounts-reset-two-factor-description",
        "fly-accounts-reset-two-factor",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let delete = modal(
        "fly-accounts-delete-heading",
        "fly-accounts-delete-description",
        "fly-accounts-delete",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let enable = ResourceAction::new(ENABLE, ActionScope::Record).configure(|action| {
        action
            .label(msg("fly-accounts-enable"))
            .requires_confirmation()
            .modal_heading(msg("fly-accounts-enable-heading"))
            .modal_description(msg("fly-accounts-enable-description"))
            .modal_submit_label(msg("fly-accounts-enable"))
    });
    vec![
        provision(),
        record_action(DISABLE, "fly-accounts-disable", Color::Danger, disable),
        enable,
        record_action(
            RESET_PASSWORD,
            "fly-accounts-reset-password",
            Color::Default,
            reset,
        ),
        record_action(
            RESET_TWO_FACTOR,
            "fly-accounts-reset-two-factor",
            Color::Danger,
            two_factor,
        ),
        record_action(DELETE, "fly-accounts-delete", Color::Danger, delete),
    ]
}

/// 开通新租户：建租户并把一个已有账户设为它的第一个管理者，之后由那个人在成员页加人。
fn provision() -> ResourceAction {
    let form = modal(
        "fly-accounts-provision-heading",
        "fly-accounts-provision-description",
        "fly-accounts-provision",
    )
    .schema((
        name_field(
            "tenant_id",
            "fly-accounts-tenant-id",
            "fly-accounts-tenant-id-hint",
        ),
        name_field(
            "tenant_name",
            "fly-accounts-tenant-name",
            "fly-accounts-tenant-name-hint",
        ),
        name_field(
            "username",
            "fly-accounts-first-manager",
            "fly-accounts-first-manager-hint",
        ),
    ));
    ResourceAction::new(PROVISION, ActionScope::Page)
        .configure(|action| action.label(msg("fly-accounts-provision")).modal(form))
}
