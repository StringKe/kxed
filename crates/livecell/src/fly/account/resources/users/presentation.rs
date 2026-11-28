//! 用户管理页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `UsersResource` 按调用者重新判定。

use super::super::{
    current_password_field, status_column, status_entry, username_column, username_entry,
};
use crate::fly::account::{AccountRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::fly::i18n::{builtin, msg};
use crate::fly::{ActionScope, ResourceAction};
use crate::sdui::{
    cell_text, BadgeColumn, ClosureCtx, Color, Infolist, Link, Modal, Rule, Schema, Table,
    TableState, Text, TextColumn, TextEntry, TextInput,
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
/// `impersonate` 是模拟登录确认页的地址，只给别人且启用中的账户；最终准入在确认页提交时由 Policy 判定。
pub(super) fn value(account: &AccountRecord, actor: i64, impersonate: Option<&str>) -> Value {
    let impersonate = impersonate
        .filter(|_| account.id != actor && !account.disabled)
        .map(|path| format!("{path}?user={}", account.id));
    json!({
        "id": account.id,
        "username": account.username,
        "display_name": account.display_name,
        "disabled": account.disabled,
        "totp_enabled": account.totp_enabled,
        "you": account.id == actor,
        "impersonate_url": impersonate,
    })
}

fn impersonate_url(ctx: &ClosureCtx<'_>) -> String {
    cell_text(ctx.get("impersonate_url"))
}

fn can_impersonate(ctx: &ClosureCtx<'_>) -> bool {
    matches!(ctx.get("impersonate_url"), Some(Value::String(_)))
}

fn two_factor_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("totp_enabled") {
        Some(Value::Bool(true)) => "fly-users-two-factor-on",
        _ => "fly-users-two-factor-off",
    };
    builtin().text(ctx, key)
}

fn password_field(label: &'static str) -> TextInput {
    TextInput::make("password")
        .label(msg(label))
        .helper_text(msg("fly-users-password-hint"))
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
        .label(msg("fly-users-two-factor"))
        .format_state_using(two_factor_text)
        .color_for("true", Color::Success);
    Table::make(state)
        .column(username_column())
        .column(TextColumn::make("display_name").label(msg("fly-users-display-name")))
        .column(status_column())
        .column(two_factor)
        .searchable()
        .search_placeholder(msg("fly-users-search"))
}

/// 行操作列里的「以此用户身份」，与停用、重置等动作共用每行平铺上限。
pub(super) fn impersonate() -> Link {
    Link::make(msg("fly-users-impersonate"), impersonate_url).visible(can_impersonate)
}

pub(super) fn form() -> Schema {
    let display_name = TextInput::make("display_name")
        .label(msg("fly-users-display-name"))
        .helper_text(msg("fly-users-display-name-hint"))
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    Schema::new()
        .component(name_field(
            "username",
            "fly-users-username",
            "fly-users-username-hint",
        ))
        .component(display_name)
        .component(password_field("fly-users-password"))
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(username_entry())
        .entry(TextEntry::make("display_name").label(msg("fly-users-display-name")))
        .entry(status_entry())
        .entry(
            TextEntry::make("totp_enabled")
                .label(msg("fly-users-two-factor"))
                .format_state_using(two_factor_text)
                .badge(),
        )
}

/// 弹窗标题、说明与提交按钮同一组文案 key 前缀；提交按钮文字与行内按钮相同，用户确认的就是看到的那个操作。
/// 成功通知是同前缀的 `-done`，写出对象与结果。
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
        "fly-users-disable-heading",
        "fly-users-disable-description",
        "fly-users-disable",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let reset = modal(
        "fly-users-reset-password-heading",
        "fly-users-reset-password-description",
        "fly-users-reset-password",
    )
    .schema((
        password_field("fly-users-new-password"),
        current_password_field(),
    ));
    let two_factor = modal(
        "fly-users-reset-two-factor-heading",
        "fly-users-reset-two-factor-description",
        "fly-users-reset-two-factor",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let delete = modal(
        "fly-users-delete-heading",
        "fly-users-delete-description",
        "fly-users-delete",
    )
    .color(Color::Danger)
    .schema([current_password_field()]);
    let enable = ResourceAction::new(ENABLE, ActionScope::Record).configure(|action| {
        action
            .label(msg("fly-users-enable"))
            .requires_confirmation()
            .modal_heading(msg("fly-users-enable-heading"))
            .modal_description(msg("fly-users-enable-description"))
            .modal_submit_label(msg("fly-users-enable"))
    });
    vec![
        provision(),
        record_action(DISABLE, "fly-users-disable", Color::Danger, disable)
            .success_notification(Text::msg("fly-users-disable-done")),
        enable.success_notification(Text::msg("fly-users-enable-done")),
        record_action(
            RESET_PASSWORD,
            "fly-users-reset-password",
            Color::Default,
            reset,
        )
        .success_notification(Text::msg("fly-users-reset-password-done")),
        record_action(
            RESET_TWO_FACTOR,
            "fly-users-reset-two-factor",
            Color::Danger,
            two_factor,
        )
        .success_notification(Text::msg("fly-users-reset-two-factor-done")),
        record_action(DELETE, "fly-users-delete", Color::Danger, delete)
            .success_notification(Text::msg("fly-users-delete-done")),
    ]
}

/// 开通新租户：建租户并把一个已有账户设为它的第一个管理员，之后由那个人在成员页加人。
fn provision() -> ResourceAction {
    let form = modal(
        "fly-users-provision-heading",
        "fly-users-provision-description",
        "fly-users-provision",
    )
    .schema((
        name_field(
            "tenant_id",
            "fly-users-tenant-id",
            "fly-users-tenant-id-hint",
        ),
        name_field(
            "tenant_name",
            "fly-users-tenant-name",
            "fly-users-tenant-name-hint",
        ),
        name_field(
            "username",
            "fly-users-first-manager",
            "fly-users-first-manager-hint",
        ),
    ));
    ResourceAction::new(PROVISION, ActionScope::Page)
        .configure(|action| action.label(msg("fly-users-provision")).modal(form))
        .success_notification(Text::msg("fly-users-provision-done"))
}

#[cfg(test)]
mod tests {
    use crate::sdui::Language;

    /// 每个动作的成功通知写出对象与结果，三种内置语言都有文案，不落到通用的「操作已完成」。
    #[test]
    fn every_action_reports_its_own_result() {
        for (tag, generic) in [("zh-CN", "操作已完成"), ("en", "Action completed")] {
            let page = Language::parse(tag).unwrap();
            for action in super::actions() {
                let notice = action.success_text(&page);
                assert!(
                    !notice.ends_with("-done"),
                    "{tag} {}: {notice}",
                    action.name()
                );
                assert_ne!(notice, generic, "{tag} {}", action.name());
            }
        }
        let zh = Language::parse("zh-CN").unwrap();
        let notices: Vec<String> = super::actions()
            .iter()
            .map(|action| action.success_text(&zh))
            .collect();
        assert_eq!(
            notices,
            [
                "已开通租户",
                "已停用用户",
                "已启用用户",
                "已重置密码",
                "已重置两步验证",
                "已删除用户"
            ]
        );
    }
}
