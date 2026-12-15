//! 页头操作按「主入口、回收站切换、已授权的页面与记录动作、删除」排成一组，风险操作总在最后。
//! 总数超过上限时主入口与切换保持平铺，其余动作补满名额，剩下的与删除收进「More」菜单；删除在菜单末尾用分隔线隔开。

use super::header_control::{
    build_header_control, normalize_header_actions, HeaderControl, WithRecord,
};
use super::{ActionScope, ActionState};
use crate::sdui::{
    ClosureCtx, Color, Link, Menu, MenuItem, OverlayPlacement, Popconfirm, RenderOperation,
    ResourcePage, Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;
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
        let projection = record.map(|(_, value)| Arc::new(value.clone()));
        let errors = BTreeMap::new();
        let viewer = self.viewer.clone().unwrap_or_else(Viewer::anonymous);
        let empty_val = Value::Null;
        let mut eval_ctx = ClosureCtx::for_render(
            &errors,
            record.map_or(&empty_val, |(_, value)| value),
            &viewer,
            RenderOperation::Direct,
            false,
        );
        if let Some((_, value)) = record {
            eval_ctx = eval_ctx.with_record(value);
        }
        let actions = normalize_header_actions(
            self.page_actions(record, &eval_ctx, projection.clone()),
            header.primary.is_some() || header.primary_taken,
        );
        let empty = ClosureCtx::empty();
        let (normal_actions, danger_actions): (Vec<HeaderControl>, Vec<HeaderControl>) = actions
            .into_iter()
            .partition(|control| !control.is_danger(&empty));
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
        let remaining_normal: Vec<HeaderControl> = normal_actions.collect();
        let has_normal_in_menu = !remaining_normal.is_empty();
        let mut menu = Menu::make(crate::fly::i18n::msg("fly-more"))
            .key("resource-page-header")
            .color(Color::Default)
            .outlined()
            .items(
                remaining_normal
                    .into_iter()
                    .map(|control| control.into_menu_item(&eval_ctx)),
            );
        if !danger_actions.is_empty() || header.delete.is_some() {
            if has_normal_in_menu {
                menu = menu.divider();
            }
            menu = menu.items(
                danger_actions
                    .into_iter()
                    .map(|control| control.into_menu_item(&eval_ctx).danger()),
            );
            if let Some(delete) = header.delete {
                // 页头贴着视口右缘，菜单向下展开，确认面板从菜单项左侧弹出才不会越出视口。
                let delete = delete.placement(OverlayPlacement::Start);
                menu = menu.item(MenuItem::popconfirm(delete).danger());
            }
        }
        match projection {
            Some(record) => page.action(WithRecord {
                inner: menu,
                record,
            }),
            None => page.action(menu),
        }
    }

    fn page_actions(
        &self,
        record: Option<(&str, &Value)>,
        eval_ctx: &ClosureCtx<'_>,
        projection: Option<Arc<Value>>,
    ) -> Vec<HeaderControl> {
        let mut bound = Vec::new();
        for action in &self.actions {
            // 仅供列内选值动作（无独立弹窗且非开关）不能作为裸页头按钮渲染。
            if action.column_only
                && action.value_field.is_some()
                && action.toggle.is_none()
                && action.effective_modal().is_none()
            {
                continue;
            }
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
            if !action.is_visible_in(eval_ctx) || !action.action.is_rendered(eval_ctx) {
                continue;
            }
            let arguments = id.clone().map(Value::String).into_iter().collect();
            let method = self.method_for(&action.name);
            let key = self.action_key(&action.name, id.as_deref());
            let record_arc = (action.scope == ActionScope::Record)
                .then(|| projection.clone())
                .flatten();
            bound.push(build_header_control(
                action, method, key, arguments, record_arc,
            ));
        }
        bound
    }
}

#[cfg(test)]
#[path = "header_tests.rs"]
mod header_tests;

#[cfg(test)]
mod page_filter_tests {
    use super::*;
    use crate::fly::ResourceAction;
    use crate::sdui::{Modal, RenderCtx};
    use kxed_view::RenderSsrExt;

    #[test]
    fn page_filters_column_only_value_field_actions_but_keeps_modal_and_toggle_actions() {
        let mut state = ActionState::new(vec![
            ResourceAction::new("set_role", ActionScope::Record)
                .value_field("role")
                .column_only(),
            ResourceAction::new("change_role", ActionScope::Record)
                .column_only()
                .configure(|a| {
                    a.label("改角色")
                        .modal(Modal::make("改角色").submit_label("保存"))
                }),
            ResourceAction::new("toggle_active", ActionScope::Record)
                .toggle("active")
                .column_only()
                .configure(|a| a.label("切换状态")),
        ]);
        for name in ["set_role", "change_role", "toggle_active"] {
            state
                .allowed
                .entry(name.to_owned())
                .or_default()
                .insert(Some("1".to_owned()));
        }
        let record = serde_json::json!({"id": "1", "role": "member", "active": true});
        let page = state.page(
            ResourcePage::make("Member"),
            Some(("1", &record)),
            PageHeader::default(),
        );
        let html = page
            .render(RenderCtx::new("test", 0), "")
            .render_to_string();
        assert!(!html.contains("set_role"), "{html}");
        assert!(html.contains("改角色"), "{html}");
        assert!(html.contains("$resource.action.toggle_active"), "{html}");
        crate::fly::ops::tests::assert_csp_subset(&html);
    }
}
