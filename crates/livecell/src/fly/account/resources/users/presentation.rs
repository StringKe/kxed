//! 用户管理页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `UsersResource` 按调用者重新判定。

use super::super::{
    current_password_field, id_column, id_entry, status_column, status_entry, username_column,
    username_entry,
};
use crate::fly::account::{AccountRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::fly::i18n::{builtin, msg};
use crate::fly::{ActionScope, ResourceAction};
use crate::sdui::{
    BadgeColumn, ClosureCtx, Color, Icon, Infolist, Link, Modal, Rule, Schema, Section, Surface,
    Table, TableState, Text, TextEntry, TextInput, Variant, cell_text,
};
use serde_json::{Value, json};

pub(super) const DISABLE: &str = "disable";
pub(super) const ENABLE: &str = "enable";
pub(super) const RESET_PASSWORD: &str = "reset_password";
pub(super) const RESET_TWO_FACTOR: &str = "reset_two_factor";
pub(super) const REVOKE_SESSIONS: &str = "revoke_sessions";
pub(super) const DELETE: &str = "delete";

/// 这几个动作接管或清掉别人的账户，执行前核对调用者自己的密码。
pub(super) const CONFIRMED: [&str; 5] = [
    DISABLE,
    RESET_PASSWORD,
    RESET_TWO_FACTOR,
    REVOKE_SESSIONS,
    DELETE,
];

/// 记录投影只有页面要显示的字段；密码哈希、安全戳与密钥不在 `AccountRecord` 里，也就进不了 store。`you` 标出调用者自己那一行。
/// `impersonate` 是模拟登录确认页的地址，只给别人且启用中的账户；最终准入在确认页提交时由 Policy 判定。
pub(super) fn value(account: &AccountRecord, actor: i64, impersonate: Option<&str>) -> Value {
    let impersonate = impersonate
        .filter(|_| account.id != actor && !account.disabled)
        .map(|path| format!("{path}?user={}", account.id));
    json!({
        "id": account.id.to_string(),
        "username": account.identifier,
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

/// 显示名作用户名下的副行，状态只读成徽标；启停留在行「更多」与详情页的动作里。
pub(super) fn table(state: &TableState) -> Table {
    let two_factor = BadgeColumn::make("totp_enabled")
        .label(msg("fly-users-two-factor"))
        .format_state_using(two_factor_text)
        .color_for("true", Color::Success);
    let username = username_column()
        .label(msg("fly-users-username-display-name"))
        .description_below(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("display_name")));
    Table::make(state)
        .column(id_column().hidden_by_default())
        .column(username)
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
        .placeholder(msg("fly-users-display-name-placeholder"))
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    let grid = crate::sdui::Grid::make(2).schema(
        Schema::new()
            .component(
                name_field("username", "fly-users-username", "fly-users-username-hint")
                    .placeholder(msg("fly-users-username-placeholder")),
            )
            .component(display_name)
            .component(password_field("fly-users-password")),
    );
    Schema::new().component(
        Section::make(msg("fly-users-label"))
            .icon(Icon::User)
            .schema(Schema::new().component(grid)),
    )
}

/// 详情正文是一张「用户概览」卡；条目横排，宽屏三列。
pub(super) fn detail(record: &Value) -> Schema {
    let overview = Schema::new().component(infolist(record));
    Schema::new().component(
        Section::make(msg("fly-users-overview"))
            .icon(Icon::User)
            .schema(overview),
    )
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .horizontal()
        .columns(1u8)
        .columns_md(3u8)
        .surface(Surface::Plain)
        .entry(username_entry())
        .entry(TextEntry::make("display_name").label(msg("fly-users-display-name")))
        .entry(id_entry())
        .entry(status_entry())
        .entry(
            TextEntry::make("totp_enabled")
                .label(msg("fly-users-two-factor"))
                .format_state_using(two_factor_text)
                .color_for("true", Color::Success)
                .badge(),
        )
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::sdui::table::{MemoryRecords, TableState};

    #[tokio::test]
    async fn users_table_hides_id_column_by_default() {
        let mut state = TableState::new(
            "users",
            MemoryRecords::new([serde_json::json!({
                "id": "usr_hidden_default_999",
                "username": "alice",
                "display_name": "Alice",
                "disabled": false,
                "totp_enabled": true
            })]),
        );
        state.load().await;
        let tbl = table(&state);
        let caps = tbl.capabilities();
        assert!(caps.declared_columns().contains(&"id".to_owned()));
        let sortable: Vec<&str> = caps.sortable_columns().collect();
        assert_eq!(sortable, vec!["id", "username"]);
        let html = tbl.render_to_string();
        assert!(html.contains("alice"), "{html}");
        assert!(html.contains(r#"type="checkbox" value="id""#), "{html}");
        assert!(!html.contains(">usr_hidden_default_999<"), "{html}");
        assert!(!html.contains(">ID</th>"), "{html}");
    }

    #[test]
    fn users_form_renders_two_column_section_and_grid_with_expected_fields() {
        let schema = form();
        assert_eq!(schema.field_names(), vec!["username", "display_name"]);
        let html = {
            let mut buf = crate::HtmlBuffer::new();
            let mut assets = crate::AssetCollector::new();
            let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
            schema.render(&ClosureCtx::empty(), &mut sink);
            buf.into_string()
        };
        assert!(html.contains("kxed-section"), "{html}");
        assert!(html.contains("kxed-grid"), "{html}");
        assert!(html.contains("--kxed-cols:2"), "{html}");
        assert!(html.contains("kxed-icon-eye"), "{html}");
        assert!(html.contains("kxed-icon-eye-off"), "{html}");
        assert!(html.contains("kxed-affix"), "{html}");
        assert!(html.contains("x-on:click=\"toggleReveal()\""), "{html}");
    }
}

/// 弹窗标题、说明与提交按钮同一组文案 key 前缀；提交按钮文字与行内按钮相同，用户确认的就是看到的那个操作。
/// 成功通知是同前缀的 `-done`，写出对象与结果。
/// 有 `risk` 色的动作画成该色描边按钮（删除不可恢复用红，停用、撤销会话与重置两步验证可逆转用橙），其余保持资源动作的 default 变体。
fn record_action(
    name: &str,
    key: &'static str,
    risk: Option<Color>,
    modal: Modal,
) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record).configure(|action| {
        let action = action.label(msg(key)).modal(modal);
        match risk {
            Some(color) => action.variant(Variant::Outline).color(color),
            None => action,
        }
    })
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
    .color(Color::Warning)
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
    .color(Color::Warning)
    .schema([current_password_field()]);
    let revoke_sessions = modal(
        "fly-users-revoke-sessions-heading",
        "fly-users-revoke-sessions-description",
        "fly-users-revoke-sessions",
    )
    .color(Color::Warning)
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
            .variant(Variant::Outline)
            .color(Color::Warning)
            .requires_confirmation()
            .modal_heading(msg("fly-users-enable-heading"))
            .modal_description(msg("fly-users-enable-description"))
            .modal_submit_label(msg("fly-users-enable"))
    });
    vec![
        enable.success_notification(Text::msg("fly-users-enable-done")),
        record_action(RESET_PASSWORD, "fly-users-reset-password", None, reset)
            .success_notification(Text::msg("fly-users-reset-password-done")),
        record_action(DISABLE, "fly-users-disable", Some(Color::Warning), disable)
            .success_notification(Text::msg("fly-users-disable-done")),
        record_action(
            RESET_TWO_FACTOR,
            "fly-users-reset-two-factor",
            Some(Color::Warning),
            two_factor,
        )
        .success_notification(Text::msg("fly-users-reset-two-factor-done")),
        record_action(
            REVOKE_SESSIONS,
            "fly-users-revoke-sessions",
            Some(Color::Warning),
            revoke_sessions,
        )
        .success_notification(Text::msg("fly-users-revoke-sessions-done")),
        record_action(DELETE, "fly-users-delete", Some(Color::Danger), delete)
            .success_notification(Text::msg("fly-users-delete-done")),
    ]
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
                "已启用用户",
                "已重置密码",
                "已停用用户",
                "已重置两步验证",
                "已撤销该用户全部活跃会话",
                "已删除用户"
            ]
        );
    }
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod presentation_tests;
