//! 成员页的表格、表单、详情与动作声明；这里只决定呈现，能不能用由 `MembersResource` 按调用者重新判定。

use super::super::roles::{display, TenantRoles};
use super::super::{status_column, status_entry, username_column, username_entry};
use crate::account::{MemberRecord, MAX_ACCOUNT_NAME_CHARS};
use crate::i18n::msg;
use crate::{ActionScope, ResourceAction};
use kxed_livecell_sdui::{
    cell_text, BadgeColumn, Closure, ClosureCtx, Color, Infolist, Modal, Rule, Schema, Select,
    SelectOption, Table, TableState, Text, TextColumn, TextEntry, TextInput,
};
use serde_json::{json, Value};

pub(super) const CHANGE_ROLE: &str = "change_role";
pub(super) const REMOVE: &str = "remove";

/// 列表与详情同一份字段；`you` 标出调用者自己那一行。
pub(super) fn value(member: &MemberRecord, caller: i64) -> Value {
    json!({
        "id": member.account.id,
        "username": member.account.username,
        "display_name": member.account.display_name,
        "role": member.role,
        "disabled": member.account.disabled,
        "you": member.account.id == caller,
    })
}

/// 选项就是应用声明的角色，按权限从高到低，显示角色的显示名；服务端另按同一份清单与授予上限校验。
/// 弹窗不预填成员现有角色，空占位让浏览器不默认选中最高的角色，必须显式选一个。
pub(super) fn role_field<R: TenantRoles>() -> Select {
    let names = R::ROLES.iter().map(|role| role.name());
    let option = |name: &'static str| {
        SelectOption::new(name, Closure::new(move |ctx| display::<R>(ctx, name)))
    };
    Select::make("role")
        .label(msg("fly-members-role"))
        .placeholder(msg("fly-members-role-placeholder"))
        .helper_text(msg("fly-members-role-hint"))
        .options(names.clone().map(option))
        .rule(Rule::required())
        .rule(Rule::in_values(names))
}

fn role_text<R: TenantRoles>(ctx: &ClosureCtx<'_>) -> String {
    display::<R>(ctx, &cell_text(ctx.get("role")))
}

pub(super) fn table<R: TenantRoles>(state: &TableState) -> Table {
    let role = BadgeColumn::make("role")
        .label(msg("fly-members-role"))
        .format_state_using(role_text::<R>);
    Table::make(state)
        .column(username_column())
        .column(TextColumn::make("display_name").label(msg("fly-users-display-name")))
        .column(role)
        .column(status_column())
}

/// 新建就是把已有账户加进本租户，这里只认用户名；开户由运维完成。
pub(super) fn form<R: TenantRoles>() -> Schema {
    let username = TextInput::make("username")
        .label(msg("fly-users-username"))
        .helper_text(msg("fly-members-username-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_ACCOUNT_NAME_CHARS))
        .trim();
    Schema::new()
        .component(username)
        .component(role_field::<R>())
}

pub(super) fn infolist<R: TenantRoles>(record: &Value) -> Infolist {
    Infolist::make(record.clone())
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

pub(super) fn actions<R: TenantRoles>() -> Vec<ResourceAction> {
    let change = Modal::make(msg("fly-members-change-role-heading"))
        .description(msg("fly-members-change-role-description"))
        .schema([role_field::<R>()])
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

#[cfg(test)]
mod tests {
    use super::super::super::roles::{TenantRole, TenantRoles};
    use kxed_livecell_sdui::Language;

    struct Roles;

    impl TenantRoles for Roles {
        const ROLES: &'static [TenantRole] =
            &[TenantRole::manager("admin"), TenantRole::new("member")];
    }

    /// 修改角色与移出各自写出结果，两种内置语言都有文案。
    #[test]
    fn member_actions_report_their_own_result() {
        let notices = |tag: &str| -> Vec<String> {
            let page = Language::parse(tag).unwrap();
            let actions = super::actions::<Roles>();
            actions
                .iter()
                .map(|action| action.success_text(&page))
                .collect()
        };
        assert_eq!(notices("zh-CN"), ["已修改角色", "已移出成员"]);
        assert_eq!(notices("en"), ["Role changed", "Member removed"]);
    }
}
