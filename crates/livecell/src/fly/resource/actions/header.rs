//! 页头操作按「主入口、回收站切换、已授权的页面与记录动作、删除」排成一组，风险操作总在最后。
//! 总数超过上限时主入口与切换保持平铺，其余动作补满名额，剩下的与删除收进「More」菜单；删除在菜单末尾用分隔线隔开。

use super::{ActionScope, ActionState};
use crate::sdui::{
    Action, Closure, ClosureCtx, Color, Link, Menu, MenuItem, OverlayPlacement, Popconfirm,
    ResourcePage, Variant,
};
use serde_json::Value;
use std::sync::Arc;

/// 页头最多平铺的操作控件数，溢出时「More」触发按钮占其中一个，与行操作上限一致。
pub(crate) const HEADER_ACTION_LIMIT: usize = 3;

/// 页面自己决定的页头操作：列表的新建、详情的编辑是主入口，详情与编辑页带删除；`toggle` 是列表与回收站之间的切换。
#[derive(Default)]
pub(crate) struct PageHeader {
    pub primary: Option<Link>,
    pub toggle: Option<Link>,
    pub delete: Option<Popconfirm>,
    /// 页面正文已存在实心主按钮（如编辑页底部「保存」）时设为 `true`，使页头所有动作降为次级样式。
    pub primary_taken: bool,
}

impl ActionState {
    /// `record` 是详情或编辑页的记录标识与投影，Record 动作带上投影，弹窗字段经 `ClosureCtx::record` 读取。
    pub fn page(
        &self,
        mut page: ResourcePage,
        record: Option<(&str, &Value)>,
        header: PageHeader,
    ) -> ResourcePage {
        let actions = normalize_header_actions(
            self.page_actions(record),
            header.primary.is_some() || header.primary_taken,
        );
        let empty = ClosureCtx::empty();
        let (normal_actions, danger_actions): (Vec<Action>, Vec<Action>) = actions
            .into_iter()
            .partition(|action| action.chrome().color.get(&empty) != Color::Danger);
        let primary = header.primary.map(Link::button);
        let toggle = header.toggle.map(Link::button);
        let count = normal_actions.len()
            + danger_actions.len()
            + usize::from(primary.is_some())
            + usize::from(toggle.is_some())
            + usize::from(header.delete.is_some());
        if count <= HEADER_ACTION_LIMIT {
            if let Some(primary) = primary {
                page = page.action(primary);
            }
            if let Some(toggle) = toggle {
                page = page.action(toggle);
            }
            page = page.actions(normal_actions);
            page = page.actions(danger_actions);
            if let Some(delete) = header.delete {
                page = page.action(delete);
            }
            return page;
        }
        let mut slots = HEADER_ACTION_LIMIT - 1;
        for link in [primary, toggle].into_iter().flatten() {
            page = page.action(link);
            slots -= 1;
        }
        let mut normal_actions = normal_actions.into_iter();
        page = page.actions(normal_actions.by_ref().take(slots));
        let remaining_normal: Vec<Action> = normal_actions.collect();
        let has_normal_in_menu = !remaining_normal.is_empty();
        let mut menu = Menu::make(crate::fly::i18n::msg("fly-more"))
            .key("resource-page-header")
            .color(Color::Default)
            .outlined()
            .items(remaining_normal.into_iter().map(MenuItem::action));
        if !danger_actions.is_empty() || header.delete.is_some() {
            if has_normal_in_menu {
                menu = menu.divider();
            }
            menu = menu.items(
                danger_actions
                    .into_iter()
                    .map(|action| MenuItem::action(action).danger()),
            );
            if let Some(delete) = header.delete {
                // 页头贴着视口右缘，菜单向下展开，确认面板从菜单项左侧弹出才不会越出视口。
                let delete = delete.placement(OverlayPlacement::Start);
                menu = menu.item(MenuItem::popconfirm(delete).danger());
            }
        }
        page.action(menu)
    }

    fn page_actions(&self, record: Option<(&str, &Value)>) -> Vec<Action> {
        let projection = record.map(|(_, value)| Arc::new(value.clone()));
        let mut bound = Vec::new();
        for action in &self.actions {
            let id = match action.scope {
                ActionScope::Page => None,
                ActionScope::Record if record.is_some() => record.map(|(id, _)| id.to_string()),
                _ => continue,
            };
            if !self
                .allowed
                .get(&action.name)
                .is_some_and(|allowed| allowed.contains(&id))
            {
                continue;
            }
            let arguments = id.clone().map(Value::String).into_iter().collect();
            let mut control = action.bound(id.as_deref(), arguments);
            if let (ActionScope::Record, Some(projection)) = (action.scope, &projection) {
                control = control.with_record(projection.clone());
            }
            bound.push(control);
        }
        bound
    }
}

/// 保证单页页头至多存在一个实心 `Color::Primary` 主按钮：其余实心 Primary 及非主动作的实心 Warning/Info 统一降为描边样式。
fn normalize_header_actions(actions: Vec<Action>, has_primary_link: bool) -> Vec<Action> {
    let mut primary_taken = has_primary_link;
    let empty = ClosureCtx::empty();
    actions
        .into_iter()
        .map(|action| {
            let is_solid_primary = action.chrome().color.get(&empty) == Color::Primary
                && action.chrome().variant.get(&empty) == Variant::Filled;
            if primary_taken {
                demote_secondary_primary(action)
            } else if is_solid_primary {
                primary_taken = true;
                action
            } else {
                demote_non_primary_filled(action)
            }
        })
        .collect()
}

fn demote_secondary_primary(mut action: Action) -> Action {
    let orig_color = action.chrome().color.clone();
    let orig_variant = action.chrome().variant.clone();
    action.chrome_mut().color = Closure::new({
        let orig_color = orig_color.clone();
        let orig_variant = orig_variant.clone();
        move |ctx| {
            let color = orig_color.get(ctx);
            let variant = orig_variant.get(ctx);
            if color == Color::Primary && variant == Variant::Filled {
                Color::Default
            } else {
                color
            }
        }
    });
    action.chrome_mut().variant = Closure::new(move |ctx| {
        let color = orig_color.get(ctx);
        let variant = orig_variant.get(ctx);
        if variant == Variant::Filled
            && matches!(color, Color::Primary | Color::Warning | Color::Info)
        {
            Variant::Outlined
        } else {
            variant
        }
    });
    action
}

fn demote_non_primary_filled(mut action: Action) -> Action {
    let orig_color = action.chrome().color.clone();
    let orig_variant = action.chrome().variant.clone();
    action.chrome_mut().variant = Closure::new(move |ctx| {
        let color = orig_color.get(ctx);
        let variant = orig_variant.get(ctx);
        if variant == Variant::Filled && matches!(color, Color::Warning | Color::Info) {
            Variant::Outlined
        } else {
            variant
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::ResourceAction;

    #[test]
    fn demotes_primary_warning_and_info_filled_when_primary_taken() {
        let primary = Action::make("publish")
            .color(Color::Primary)
            .variant(Variant::Filled);
        let warning = Action::make("suspend")
            .color(Color::Warning)
            .variant(Variant::Filled);
        let info = Action::make("sync")
            .color(Color::Info)
            .variant(Variant::Filled);
        let normalized = normalize_header_actions(vec![primary, warning, info], true);
        let ctx = ClosureCtx::empty();

        assert_eq!(normalized[0].chrome().color.get(&ctx), Color::Default);
        assert_eq!(normalized[0].chrome().variant.get(&ctx), Variant::Outlined);
        assert_eq!(normalized[1].chrome().color.get(&ctx), Color::Warning);
        assert_eq!(normalized[1].chrome().variant.get(&ctx), Variant::Outlined);
        assert_eq!(normalized[2].chrome().color.get(&ctx), Color::Info);
        assert_eq!(normalized[2].chrome().variant.get(&ctx), Variant::Outlined);
    }

    #[test]
    fn keeps_first_solid_primary_but_demotes_warning_and_info_filled() {
        let warning = Action::make("warn")
            .color(Color::Warning)
            .variant(Variant::Filled);
        let primary = Action::make("publish")
            .color(Color::Primary)
            .variant(Variant::Filled);
        let second_primary = Action::make("promote")
            .color(Color::Primary)
            .variant(Variant::Filled);
        let normalized = normalize_header_actions(vec![warning, primary, second_primary], false);
        let ctx = ClosureCtx::empty();

        assert_eq!(normalized[0].chrome().color.get(&ctx), Color::Warning);
        assert_eq!(normalized[0].chrome().variant.get(&ctx), Variant::Outlined);
        assert_eq!(normalized[1].chrome().color.get(&ctx), Color::Primary);
        assert_eq!(normalized[1].chrome().variant.get(&ctx), Variant::Filled);
        assert_eq!(normalized[2].chrome().color.get(&ctx), Color::Default);
        assert_eq!(normalized[2].chrome().variant.get(&ctx), Variant::Outlined);
    }

    #[test]
    fn page_moves_danger_actions_into_more_menu_when_overflowing() {
        let mut state = ActionState::new(vec![
            ResourceAction::new("disable", ActionScope::Record)
                .configure(|a| a.label("Disable").color(Color::Danger)),
            ResourceAction::new("reset_password", ActionScope::Record)
                .configure(|a| a.label("Reset password").color(Color::Default)),
            ResourceAction::new("revoke", ActionScope::Record)
                .configure(|a| a.label("Revoke").color(Color::Danger)),
            ResourceAction::new("delete_user", ActionScope::Record)
                .configure(|a| a.label("Delete").color(Color::Danger)),
        ]);
        for name in ["disable", "reset_password", "revoke", "delete_user"] {
            state
                .allowed
                .entry(name.to_owned())
                .or_default()
                .insert(Some("1".to_owned()));
        }
        let record = Value::Null;
        let page = state.page(
            ResourcePage::make("User"),
            Some(("1", &record)),
            PageHeader::default(),
        );
        use kxed_view::RenderSsrExt;
        let html = page
            .render(crate::sdui::RenderCtx::new("test", 0), "")
            .render_to_string();
        let panel_idx = html
            .find("id=\"kxed-menu-resource-page-header\"")
            .expect("overflow menu");
        let (inline, folded) = html.split_at(panel_idx);
        assert!(inline.contains("Reset password"), "{inline}");
        assert!(!inline.contains("Disable"), "{inline}");
        assert!(folded.contains("Disable"), "{folded}");
        assert!(folded.contains("Revoke"), "{folded}");
        assert!(folded.contains("Delete"), "{folded}");
    }
}
