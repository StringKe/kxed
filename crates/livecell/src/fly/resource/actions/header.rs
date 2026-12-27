//! 页头操作按「主入口、回收站切换、已授权的页面与记录动作、删除」排成一组，风险操作总在最后。
//! 删除在「More」菜单末尾，用分隔线隔开，菜单里只会有它一项时直接平铺；总数超过上限时主入口与切换保持平铺，其余动作补满名额，剩下的也收进「More」。

use super::header_control::{HeaderControl, WithRecord, build_header_control};
use super::{ActionKind, ActionScope, ActionState, ResourceAction};
use crate::sdui::{
    Action, Closure, ClosureCtx, Color, Link, Menu, MenuItem, RenderOperation, ResourcePage,
    Schema, SchemaNode, TableState, Variant, Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 页头最多平铺的操作控件数，溢出时「More」触发按钮占其中一个，与行操作上限一致。
pub(crate) const HEADER_ACTION_LIMIT: usize = 3;

/// 页面自己决定的页头操作：列表的新建、详情的编辑是主入口，详情与编辑页带删除；`toggle` 是列表与回收站之间的切换。
/// `table` 是 `query_link` 动作取查询串的表格。
#[derive(Default)]
pub(crate) struct PageHeader<'a> {
    pub primary: Option<Link>,
    pub toggle: Option<Link>,
    pub delete: Option<Action>,
    pub table: Option<&'a TableState>,
}

impl ResourceAction {
    /// 开关只属于列；仅供列内选值且无独立弹窗的动作也不能作为裸页头按钮渲染。
    fn is_column_control(&self) -> bool {
        self.column_only
            && (self.toggle.is_some()
                || (self.value_field.is_some() && self.effective_modal().is_none()))
    }

    /// 单条记录的页头会放这个动作；放行与按记录的可见性另判。
    pub(crate) fn in_record_header(&self) -> bool {
        self.scope == ActionScope::Record && !self.in_toolbar && !self.is_column_control()
    }
}

impl ActionState {
    /// `record` 是详情或编辑页的记录标识与投影，Record 动作带上投影，弹窗字段经 `ClosureCtx::record` 读取。
    pub fn page(
        &self,
        page: ResourcePage,
        record: Option<(&str, &Value)>,
        header: PageHeader<'_>,
    ) -> ResourcePage {
        page.actions(self.controls(record, header, Some(false), "resource-page-header"))
    }

    /// 列表页表格工具条里 `in_toolbar` 的 Page 动作；放行、可见与「More」溢出和页头同一套，没有一个放行时是 `None`。
    pub(crate) fn toolbar(&self, table: &TableState) -> Option<Schema> {
        let header = PageHeader {
            table: Some(table),
            ..PageHeader::default()
        };
        self.toolbar_schema(header, Some(true))
    }

    /// 嵌入式列表没有自己的页头行：主入口、回收站切换与全部 Page 动作合成一组进表格工具条。
    pub(crate) fn embedded_toolbar(&self, header: PageHeader<'_>) -> Option<Schema> {
        self.toolbar_schema(header, None)
    }

    fn toolbar_schema(&self, header: PageHeader<'_>, in_toolbar: Option<bool>) -> Option<Schema> {
        let controls = self.controls(None, header, in_toolbar, "resource-table-toolbar");
        (!controls.is_empty()).then(|| Schema::new().components(controls))
    }

    /// `in_toolbar` 为 `None` 时不分位置，取全部动作。
    pub(super) fn controls(
        &self,
        record: Option<(&str, &Value)>,
        header: PageHeader<'_>,
        in_toolbar: Option<bool>,
        menu_key: &str,
    ) -> Vec<SchemaNode> {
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
        let actions = self.page_actions(
            record,
            &eval_ctx,
            projection.clone(),
            in_toolbar,
            header.table,
        );
        pack_header_controls(
            header,
            actions,
            &eval_ctx,
            projection,
            menu_key,
            HEADER_ACTION_LIMIT,
        )
    }

    fn page_actions(
        &self,
        record: Option<(&str, &Value)>,
        eval_ctx: &ClosureCtx<'_>,
        projection: Option<Arc<Value>>,
        in_toolbar: Option<bool>,
        table: Option<&TableState>,
    ) -> Vec<(bool, HeaderControl)> {
        let mut bound = Vec::new();
        // 详情页头第一个平铺的主色动作画成实心，其余保持描边，主次一眼可辨。
        let mut solid_free = record.is_some();
        for action in &self.actions {
            if in_toolbar.is_some_and(|wanted| action.in_toolbar != wanted) {
                continue;
            }
            if action.is_column_control() {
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
            let mut control = if action.kind == ActionKind::QueryLink {
                match action.query_link_control(table, eval_ctx) {
                    Some(control) => control,
                    None => continue,
                }
            } else {
                build_header_control(action, method, key, arguments, record_arc)
            };
            // 可见性上面已按记录裁决过。页头渲染时 ctx 的 state 是页面而不是记录，`visible` 再求一次读不到记录字段，
            // 会把已放行的动作又藏起来，「More」里没有可见项时整个菜单都不出。
            control.chrome_mut().visible = Closure::value(true);
            let chrome = control.chrome_mut();
            if solid_free
                && !action.in_more_menu
                && chrome.variant.get(eval_ctx).is_none()
                && chrome.color.get(eval_ctx) == Color::Primary
            {
                chrome.variant = Closure::value(Some(Variant::Filled));
                solid_free = false;
            }
            bound.push((action.in_more_menu, control));
        }
        bound
    }
}

/// 统一页头/工具区排版：平铺至多 `inline_limit` 个操作，放不下的收进「更多」菜单，危险项放在分隔线之后。
pub(crate) fn pack_header_controls(
    header: PageHeader<'_>,
    actions: Vec<(bool, HeaderControl)>,
    eval_ctx: &ClosureCtx<'_>,
    projection: Option<Arc<Value>>,
    menu_key: &str,
    inline_limit: usize,
) -> Vec<SchemaNode> {
    let (mut pinned, mut actions): (Vec<_>, Vec<_>) =
        actions.into_iter().partition(|(in_menu, _)| *in_menu);
    let primary = header.primary.map(Link::button);
    let toggle = header.toggle.map(Link::button);
    // `in_more_menu` 的动作与内置删除归「More」，触发键先占一个名额，其余照常平铺。
    let menu_items = pinned.len() + usize::from(header.delete.is_some());
    let count = actions.len() + usize::from(primary.is_some()) + usize::from(toggle.is_some());
    let fits = count + usize::from(menu_items > 0) <= inline_limit;
    // 菜单里只会有一项时，这一项与触发键占的名额一样，直接平铺，与列表行一致。
    let lone = fits && menu_items == 1;
    if lone {
        actions.append(&mut pinned);
    }
    let split = |controls: Vec<(bool, HeaderControl)>| -> (Vec<HeaderControl>, Vec<HeaderControl>) {
        controls
            .into_iter()
            .map(|(_, control)| control)
            .partition(|control| !control.is_danger(eval_ctx))
    };
    let (pinned_normal, pinned_danger) = split(pinned);
    let (normal_actions, danger_actions) = split(actions);
    let mut nodes: Vec<SchemaNode> = Vec::new();
    if fits {
        nodes.extend(primary.map(SchemaNode::component));
        nodes.extend(toggle.map(SchemaNode::component));
        nodes.extend(normal_actions.into_iter().map(SchemaNode::component));
        nodes.extend(danger_actions.into_iter().map(SchemaNode::component));
        if lone {
            nodes.extend(header.delete.map(SchemaNode::component));
        } else if menu_items > 0 {
            let menu = more_menu(
                menu_key,
                pinned_normal,
                pinned_danger,
                header.delete,
                eval_ctx,
            );
            nodes.push(with_record(menu, projection));
        }
        return nodes;
    }
    let mut slots = inline_limit.saturating_sub(1);
    for link in [primary, toggle].into_iter().flatten() {
        nodes.push(SchemaNode::component(link));
        slots = slots.saturating_sub(1);
    }
    let mut normal_actions = normal_actions.into_iter();
    nodes.extend(
        normal_actions
            .by_ref()
            .take(slots)
            .map(SchemaNode::component),
    );
    let normal: Vec<HeaderControl> = normal_actions.chain(pinned_normal).collect();
    let danger: Vec<HeaderControl> = danger_actions.into_iter().chain(pinned_danger).collect();
    let menu = more_menu(menu_key, normal, danger, header.delete, eval_ctx);
    nodes.push(with_record(menu, projection));
    nodes
}

/// 「More」菜单：普通动作在前，风险动作与删除在后并用分隔线隔开。
fn more_menu(
    key: &str,
    normal: Vec<HeaderControl>,
    danger: Vec<HeaderControl>,
    delete: Option<Action>,
    ctx: &ClosureCtx<'_>,
) -> Menu {
    let has_normal = !normal.is_empty();
    let mut menu = Menu::make(crate::fly::i18n::msg("fly-more"))
        .key(key)
        .variant_default()
        .icon(crate::sdui::icons::chevron_down())
        .icon_after()
        .items(
            normal
                .into_iter()
                .map(|control| control.into_menu_item(ctx)),
        );
    if danger.is_empty() && delete.is_none() {
        return menu;
    }
    if has_normal {
        menu = menu.divider();
    }
    menu = menu.items(
        danger
            .into_iter()
            .map(|control| control.into_menu_item(ctx).danger()),
    );
    if let Some(delete) = delete {
        menu = menu.item(MenuItem::action(delete).danger());
    }
    menu
}

/// Record 动作的弹窗经 `ClosureCtx::record` 读投影，菜单要带着记录渲染。
fn with_record(menu: Menu, projection: Option<Arc<Value>>) -> SchemaNode {
    match projection {
        Some(record) => SchemaNode::component(WithRecord {
            inner: menu,
            record,
        }),
        None => SchemaNode::component(menu),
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
    fn page_filters_column_only_value_field_and_toggle_actions_but_keeps_modal_actions() {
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
        assert!(!html.contains("toggle_active"), "{html}");
        crate::fly::ops::tests::assert_csp_subset(&html);
    }
}
