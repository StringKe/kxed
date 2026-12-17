use super::row_control::{build_row_control, more, row_delete, RowControl, RowDelete, RowLink};
use super::state::{action_key_for_namespace, method_for_namespace};
use super::{ActionScope, ActionState, ResourceAction};
use crate::sdui::{
    cell_text, ClosureCtx, Color, Link, MenuItem, OverlayPlacement, RenderSink, SchemaComponent,
    Table,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// 列表与回收站的行操作列贴在行尾，横向滚动时仍可见；列宽随按钮个数，不按固定值截断。
pub(crate) const ROW_ACTIONS_WIDTH: &str = "max-content";

/// 行操作列的折叠阈值。默认同一资源的行会因动作数不同而布局不同；要整列一致时，把 `fold_delete_from` 设成 `usize::MAX` 让删除始终平铺，或设成 `0` 让它始终收进「More」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowActionLayout {
    /// 每行最多平铺的操作控件数，「More」触发按钮与删除各占一个。
    pub inline_limit: usize,
    /// 删除之外已有这么多个操作时，删除收进「More」，平铺的只留常用操作。
    pub fold_delete_from: usize,
}

impl Default for RowActionLayout {
    fn default() -> Self {
        Self {
            inline_limit: 3,
            fold_delete_from: 2,
        }
    }
}

impl ActionState {
    /// 查看、编辑、Record 动作与删除合成一组行操作；Bulk 动作进表格选中后出现的 ActionBar。
    pub fn table(
        &self,
        table: Table,
        key_field: &'static str,
        links: fn() -> Vec<Link>,
        record_links: Vec<RowLink>,
        delete: Option<RowDelete>,
    ) -> Table {
        let claimed: BTreeSet<String> = table.claimed_action_names().into_iter().collect();
        self.build_table(table, key_field, links, record_links, delete, &claimed)
    }

    #[allow(dead_code)]
    pub fn table_with_claimed(
        &self,
        table: Table,
        key_field: &'static str,
        links: fn() -> Vec<Link>,
        record_links: Vec<RowLink>,
        delete: Option<RowDelete>,
        claimed: &BTreeSet<String>,
    ) -> Table {
        let mut merged: BTreeSet<String> = table.claimed_action_names().into_iter().collect();
        merged.extend(claimed.iter().cloned());
        self.build_table(table, key_field, links, record_links, delete, &merged)
    }

    fn build_table(
        &self,
        mut table: Table,
        key_field: &'static str,
        links: fn() -> Vec<Link>,
        record_links: Vec<RowLink>,
        delete: Option<RowDelete>,
        claimed: &BTreeSet<String>,
    ) -> Table {
        if !claimed.is_empty() {
            table = table.with_row_action_bindings(self.row_action_bindings());
        }
        let mut record = Vec::new();
        for action in &self.actions {
            let Some(allowed) = self
                .allowed
                .get(&action.name)
                // 没有行时无从授权：声明过的 Record 与 Bulk 动作照样占住操作列与选择列，结果为空前后表头列集合一致。
                .filter(|keys| {
                    !keys.is_empty()
                        || (matches!(action.scope, ActionScope::Record | ActionScope::Bulk)
                            && self.records.is_empty())
                })
                .cloned()
            else {
                continue;
            };
            match action.scope {
                ActionScope::Record => {
                    let hidden_in_row = (action.column_only || claimed.contains(&action.name))
                        && !action.also_in_row_actions;
                    if !hidden_in_row {
                        record.push((action.clone(), allowed));
                    }
                }
                ActionScope::Bulk if self.bulk => {
                    table = table.selectable().bulk_action(BulkAction {
                        action: action.clone(),
                        allowed,
                        method: self.method_for(&action.name),
                        key: self.action_key(&action.name, None),
                    });
                }
                _ => {}
            }
        }
        let leads = record_links.iter().any(|link| !link.accompanies);
        if record.is_empty() && links().is_empty() && !leads && delete.is_none() {
            return table;
        }
        table
            .row_action(RowActions {
                links,
                actions: record,
                record_links,
                delete,
                key_field,
                namespace: self.namespace.clone(),
                layout: self.row_layout,
            })
            .fixed_actions(ROW_ACTIONS_WIDTH)
    }
}

/// 一行的操作：查看、编辑、`row_links` 的链接与已授权的 Record 动作依次排列，超过上限时收进与页头同一套的「More」菜单；删除固定在末尾，其他操作已有两个以上时收进「More」，否则平铺。
/// 行内控件一律是 ghost 按钮，表格样式再压到 compact 高，与 SDUI 自带的行内控件一致。
struct RowActions {
    links: fn() -> Vec<Link>,
    actions: Vec<(ResourceAction, BTreeSet<Option<String>>)>,
    record_links: Vec<RowLink>,
    delete: Option<RowDelete>,
    key_field: &'static str,
    namespace: Option<String>,
    layout: RowActionLayout,
}

impl SchemaComponent for RowActions {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let id = cell_text(ctx.get(self.key_field));
        if id.is_empty() {
            if !self.actions.is_empty() || !self.record_links.is_empty() || self.delete.is_some() {
                let available_fields: Vec<&str> = ctx
                    .get("")
                    .and_then(Value::as_object)
                    .map(|map| map.keys().map(String::as_str).collect())
                    .unwrap_or_default();
                tracing::warn!(
                    target: "kxed::livecell",
                    key_field = self.key_field,
                    ?available_fields,
                    "Fly row actions skipped because record is missing key_field; check ResourceContract::key_field()"
                );
            }
            return;
        }
        // 行上下文的求值根就是这行记录投影，交给行内 Record 动作的弹窗经 `ClosureCtx::record` 读取。
        let row;
        let ctx = match ctx.get("") {
            Some(record) => {
                row = ctx.with_record(record);
                &row
            }
            None => ctx,
        };
        // 先按 `is_rendered` 过滤再计数：不提前整树渲染弹窗，避免被收进「更多」的动作重复渲染两遍。
        let record_links = self
            .record_links
            .iter()
            .filter_map(|link| link.link(&id))
            .map(|link| RowControl::Link(Box::new(link)));
        let links = (self.links)()
            .into_iter()
            .map(|link| RowControl::Link(Box::new(link.subtle().color(Color::Gray))));
        let actions = self
            .actions
            .iter()
            .filter(|(_, allowed)| allowed.contains(&Some(id.clone())))
            .map(|(action, _)| {
                let method = method_for_namespace(self.namespace.as_deref(), &action.name);
                let key =
                    action_key_for_namespace(self.namespace.as_deref(), &action.name, Some(&id));
                let control = build_row_control(
                    action,
                    method,
                    key,
                    vec![Value::String(id.clone())],
                    OverlayPlacement::Start,
                );
                (action.in_more_menu, control)
            });
        let (pinned, actions): (Vec<_>, Vec<_>) = record_links
            .chain(links)
            .map(|control| (false, control))
            .chain(actions)
            .filter(|(_, control)| control.is_rendered(ctx))
            .partition(|(in_menu, _)| *in_menu);
        let actions: Vec<RowControl> = actions.into_iter().map(|(_, control)| control).collect();
        let delete = self
            .delete
            .as_ref()
            .filter(|delete| (delete.allowed)(id.as_str()));
        let layout = self.layout;
        let fold_delete =
            delete.is_some() && actions.len() + pinned.len() >= layout.fold_delete_from;
        let reserved = usize::from(delete.is_some() && !fold_delete);
        // 有 `in_more_menu` 的动作时「More」触发键必定出现，平铺名额先让出一格给它。
        let menu_slot = usize::from(!pinned.is_empty());
        let inline = if !fold_delete && actions.len() + reserved + menu_slot <= layout.inline_limit
        {
            actions.len()
        } else {
            layout.inline_limit.saturating_sub(1 + reserved)
        };
        let mut folded = Vec::new();
        for (index, control) in actions.into_iter().enumerate() {
            if index < inline {
                control.render_inline(ctx, sink);
            } else {
                folded.push(control.into_menu_item(ctx));
            }
        }
        folded.extend(
            pinned
                .into_iter()
                .map(|(_, control)| control.into_menu_item(ctx)),
        );
        // 宽屏的删除贴在行内；窄屏的卡片把它收进「更多」，避免常驻删除入口误触。两份同一个动作，样式只显示其一，行里已有「更多」时并进同一个菜单。
        let mut narrow_menu = None;
        if let Some(delete) = delete.filter(|_| fold_delete) {
            folded.push(MenuItem::action(row_delete(delete, &id, ":menu")));
        } else if let Some(delete) = delete {
            let narrow = MenuItem::action(row_delete(delete, &id, ":menu").class(NARROW_ONLY));
            if folded.is_empty() {
                narrow_menu = Some(more(&id, "row-narrow").class(NARROW_ONLY).item(narrow));
            } else {
                folded.push(narrow);
            }
        }
        if !folded.is_empty() {
            more(&id, "row").items(folded).render_schema(ctx, sink);
        }
        if let Some(delete) = delete.filter(|_| !fold_delete) {
            row_delete(delete, &id, "")
                .class(WIDE_ONLY)
                .render_schema(ctx, sink);
        }
        if let Some(menu) = narrow_menu {
            menu.render_schema(ctx, sink);
        }
    }
}

/// 表格窄屏堆叠成卡片时只显示其中一份，规则在 `table-stack.css`。
const WIDE_ONLY: &str = "kxed-row-wide-only";
const NARROW_ONLY: &str = "kxed-row-narrow-only";

/// 渲染时的选中集合只决定按钮是否出现，执行对象在应用时按表格当前选中解析。
struct BulkAction {
    action: ResourceAction,
    allowed: BTreeSet<Option<String>>,
    method: String,
    key: String,
}

impl SchemaComponent for BulkAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(ids) = ctx.get("selected").and_then(Value::as_array) else {
            return;
        };
        let granted = ids.iter().all(|id| {
            id.as_str()
                .is_some_and(|id| self.allowed.contains(&Some(id.to_string())))
        });
        if ids.is_empty() || !granted {
            return;
        }
        let control = build_row_control(
            &self.action,
            self.method.clone(),
            self.key.clone(),
            Vec::new(),
            OverlayPlacement::Top,
        );
        if control.is_rendered(ctx) {
            control.render_inline(ctx, sink);
        }
    }
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod presentation_tests;
