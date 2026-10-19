//! 账户页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `AccountsResource` 按调用者重新判定。

use super::super::status_column;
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

/// 记录投影只有页面要显示的五个字段；密码哈希、安全戳与密钥不在 `AccountRecord` 里，也就进不了 store。
pub(super) fn value(account: &AccountRecord) -> Value {
    json!({
        "id": account.id,
        "username": account.username,
        "display_name": account.display_name,
        "disabled": account.disabled,
        "totp_enabled": account.totp_enabled,
    })
}

fn two_factor_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("totp_enabled") {
        Some(Value::Bool(true)) => "fly-accounts-two-factor-on",
        _ => "fly-accounts-two-factor-off",
    };
    builtin().text(ctx, key)
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    builtin().text(ctx, super::super::status_key(ctx))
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

pub(super) fn table(state: &TableState) -> Table {
    let two_factor = BadgeColumn::make("totp_enabled")
        .label(msg("fly-accounts-two-factor"))
        .format_state_using(two_factor_text)
        .color_for("true", Color::Success);
    Table::make(state)
        .column(TextColumn::make("username").label(msg("fly-accounts-username")))
        .column(TextColumn::make("display_name").label(msg("fly-accounts-display-name")))
        .column(status_column())
        .column(two_factor)
        .searchable()
        .search_placeholder(msg("fly-accounts-search"))
}

pub(super) fn form() -> Schema {
    let username = TextInput::make("username")
        .label(msg("fly-accounts-username"))
        .helper_text(msg("fly-accounts-username-hint"))
        .autocomplete("off")
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    let display_name = TextInput::make("display_name")
        .label(msg("fly-accounts-display-name"))
        .helper_text(msg("fly-accounts-display-name-hint"))
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    Schema::new()
        .component(username)
        .component(display_name)
        .component(password_field("fly-accounts-password"))
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(TextEntry::make("username").label(msg("fly-accounts-username")))
        .entry(TextEntry::make("display_name").label(msg("fly-accounts-display-name")))
        .entry(
            TextEntry::make("disabled")
                .label(msg("fly-accounts-status"))
                .format_state_using(status_text),
        )
        .entry(
            TextEntry::make("totp_enabled")
                .label(msg("fly-accounts-two-factor"))
                .format_state_using(two_factor_text),
        )
}

/// 停用与启用都先确认，确认框写出这一步对会话的影响；按钮文字与确认按钮相同，用户确认的就是看到的那个操作。
fn confirmed(
    name: &str,
    label: &'static str,
    heading: &'static str,
    description: &'static str,
    color: Color,
) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record).configure(|action| {
        action
            .label(msg(label))
            .color(color)
            .requires_confirmation()
            .modal_heading(msg(heading))
            .modal_description(msg(description))
            .modal_submit_label(msg(label))
    })
}

pub(super) fn actions() -> Vec<ResourceAction> {
    let reset = Modal::make(msg("fly-accounts-reset-password-heading"))
        .description(msg("fly-accounts-reset-password-description"))
        .schema([password_field("fly-accounts-new-password")])
        .submit_label(msg("fly-accounts-reset-password"));
    vec![
        confirmed(
            DISABLE,
            "fly-accounts-disable",
            "fly-accounts-disable-heading",
            "fly-accounts-disable-description",
            Color::Danger,
        ),
        confirmed(
            ENABLE,
            "fly-accounts-enable",
            "fly-accounts-enable-heading",
            "fly-accounts-enable-description",
            Color::Default,
        ),
        ResourceAction::new(RESET_PASSWORD, ActionScope::Record).configure(|action| {
            action
                .label(msg("fly-accounts-reset-password"))
                .modal(reset)
        }),
    ]
}
