use super::row_control::{RowControl, RowDelete, RowLink, build_row_control, more, row_delete};
use super::state::{action_key_for_namespace, method_for_namespace};
use super::{ActionScope, ActionState, ResourceAction};
use crate::fly::resource::feedback::MENU_DELETE_SUFFIX;
use crate::sdui::{
    ClosureCtx, Color, Link, MenuItem, OverlayPlacement, RenderSink, SchemaComponent, Table,
    cell_text,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// 列表与回收站的行操作列贴在行尾，横向滚动时仍可见；列宽随按钮个数，不按固定值截断。
pub(crate) const ROW_ACTIONS_WIDTH: &str = "max-content";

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
                    if action.also_bulk && self.bulk {
                        table = table.selectable().bulk_action(BulkAction {
                            action: action.clone(),
                            allowed: allowed.clone(),
                            method: self.method_for(&action.name),
                            key: self.action_key(&action.name, None),
                        });
                    }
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
        if record.is_empty() && links().is_empty() && record_links.is_empty() && delete.is_none() {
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
                inline_limit: self.row_inline_limit,
            })
            .fixed_actions(ROW_ACTIONS_WIDTH)
    }
}

/// 一行的操作：编辑、`row_links` 的链接、已授权的 Record 动作与删除依次排列，全部不超过 `inline_limit` 个时都平铺，否则只平铺前 `inline_limit` 个，其余收进与页头同一套的「More」菜单。
/// 行内控件一律是 ghost 按钮，表格样式再压到 compact 高，与 SDUI 自带的行内控件一致。
struct RowActions {
    links: fn() -> Vec<Link>,
    actions: Vec<(ResourceAction, BTreeSet<Option<String>>)>,
    record_links: Vec<RowLink>,
    delete: Option<RowDelete>,
    key_field: &'static str,
    namespace: Option<String>,
    inline_limit: usize,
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
        let total = actions.len() + usize::from(delete.is_some());
        let mut actions = actions.into_iter();
        let mut inline: Vec<RowControl> = actions.by_ref().take(self.inline_limit).collect();
        let mut overflow: Vec<RowControl> = actions
            .chain(pinned.into_iter().map(|(_, control)| control))
            .collect();
        // 删除排在最后、同样占平铺名额：放不下，或行里本来就有「更多」时，收进菜单底部，不在行尾另放一份。
        let mut fold_delete =
            delete.is_some() && (total > self.inline_limit || !overflow.is_empty());
        // 菜单里只剩一项时不值得多点一下，直接平铺这一项。
        if overflow.len() + usize::from(fold_delete) == 1 {
            inline.append(&mut overflow);
            fold_delete = false;
        }
        for control in inline {
            control.render_inline(ctx, sink);
        }
        // 稳定排序：同色保持声明顺序，红色项前由菜单自动加分隔线。
        overflow.sort_by_key(|control| control.tone(ctx));
        let mut folded: Vec<MenuItem> = overflow
            .into_iter()
            .map(|control| control.into_menu_item(ctx))
            .collect();
        // 宽屏的删除贴在行内；窄屏的卡片把它收进单独的「更多」，避免常驻删除入口误触。两份同一个动作，样式只显示其一。
        let mut narrow_menu = None;
        if let Some(delete) = delete.filter(|_| fold_delete) {
            folded.push(MenuItem::action(row_delete(
                delete,
                &id,
                MENU_DELETE_SUFFIX,
            )));
        } else if let Some(delete) = delete {
            let narrow = row_delete(delete, &id, MENU_DELETE_SUFFIX).class(NARROW_ONLY);
            let narrow = MenuItem::action(narrow);
            narrow_menu = Some(more(&id, "row-narrow").class(NARROW_ONLY).item(narrow));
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
