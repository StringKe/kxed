//! 表格控件事件到查询的映射。表名不完全相同一律 Ignored：一页多表时，`users` 的翻页绝不能落到 `users_archive` 上。

use super::expansion::{KEY_DETAILS, KEY_EXPANDED};
use super::{TableState, KEY_SELECTED, TABLE_FIELD_ROOT};
use crate::sdui::table::query::{
    SortDirection, TableDensity, TableGroup, TableSort, DEFAULT_PER_PAGE,
};
use crate::sdui::table::url::{
    decode_filter_value, element_shape, FILTER_PREFIX, KEY_COLUMNS, KEY_CURSOR, KEY_DENSITY,
    KEY_DIRECTION, KEY_GROUP, KEY_GROUP_DIRECTION, KEY_ORDER, KEY_PAGE, KEY_PER_PAGE, KEY_SEARCH,
    KEY_SORT, KEY_TAB, SEARCH_PREFIX,
};
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx};
use serde_json::Value;
use std::collections::BTreeSet;

/// 列设置里上下移按钮的意图键：`{"$move": "<列名>", "by": -1}`。
pub const COLUMN_MOVE: &str = "$move";

/// 一条事件对这张表的意义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEvent {
    /// 目标不属于本表，调用方必须原样放行给其他组件。
    Ignored,
    /// 已应用，但结果集没变，不需要重新取数。列可见性切换落在这里。
    Unchanged,
    /// 结果集变了，需要重新取数。
    Reload,
}

impl TableEvent {
    /// 事件是否被本表接下。凡是接下的事件都可能改变 URL 状态，产品据此决定要不要调用 `TableState::sync_url`。
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Unchanged | Self::Reload)
    }
}

impl TableState {
    /// 应用一条事件。返回 `Reload` 时选中集合同时作废，否则批量动作会作用到当前结果集里已经不存在的记录上；`keep_selection_on_reload` 关闭这条清空。
    pub fn apply_event(&mut self, event: &ComponentEvent) -> TableEvent {
        if event.target == self.reload_action() {
            if self.deselect_on_reload {
                self.selection_stale = true;
            }
            return TableEvent::Reload;
        }
        let before = self.query.clone();
        let applied = match &event.operation {
            ComponentOperation::Update { value } => self
                .event_key(&event.target)
                .is_some_and(|key| self.apply_key(key, value)),
            ComponentOperation::Call { params, .. } => {
                self.apply_filters_call(&event.target, params)
            }
        };
        if !applied {
            return TableEvent::Ignored;
        }
        if self.query.has_same_data(&before) {
            return TableEvent::Unchanged;
        }
        if self.deselect_on_reload {
            self.selection_stale = true;
        }
        TableEvent::Reload
    }

    /// 应用事件，需要时顺带取数；展开集合变了时取回懒加载子行与展开行数据。
    /// 组件的 `event` 直接把事件转发到这里即可。
    pub async fn handle_event(&mut self, event: &ComponentEvent) -> TableEvent {
        let outcome = self.apply_event(event);
        match outcome {
            TableEvent::Reload => self.load().await,
            TableEvent::Unchanged => self.load_expansion().await,
            TableEvent::Ignored => {}
        }
        outcome
    }

    /// 组件 `event` 的入口：在 `handle_event` 之外把意图在应用时解析出的结果（整页选择、树形勾选、展开集合与列顺序）经 `EventCtx::write_field` 写回。
    /// store 与快照里因此只有解析后的值，重挂回放不会把同一个切换意图再执行一次。
    pub async fn handle(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> TableEvent {
        let outcome = self.handle_event(event).await;
        for (path, value) in self.pending_writes.drain(..) {
            ctx.write_field(path, value);
        }
        outcome
    }

    fn event_key<'a>(&self, target: &'a str) -> Option<&'a str> {
        let rest = target
            .strip_prefix("field:")?
            .strip_prefix(TABLE_FIELD_ROOT)?
            .strip_prefix('.')?;
        let (table, key) = rest.split_once('.')?;
        (table == self.field_segment() && !key.is_empty()).then_some(key)
    }

    /// 未声明的搜索、排序、分组与筛选键仍算本表的事件，只是不改查询：返回 Unchanged，既不报错也不把这个键写回 URL。
    fn apply_key(&mut self, key: &str, value: &Value) -> bool {
        if self.apply_draft_key(key, value) {
            return true;
        }
        if let Some(name) = key.strip_prefix(FILTER_PREFIX) {
            if self.capabilities().allows_filter(name) {
                let coerced = self.filter_value(name, value);
                self.query.set_filter(name, coerced);
            }
            return true;
        }
        if let Some(column) = key.strip_prefix(SEARCH_PREFIX) {
            if self.capabilities().allows_column_search(column) {
                self.query.set_column_search(column, text(value));
            }
            return true;
        }
        match key {
            KEY_PAGE if !self.query.uses_cursor() => {
                self.query.set_page(unsigned(value).unwrap_or(1))
            }
            KEY_CURSOR if self.query.uses_cursor() => self.query.set_cursor(Some(text(value))),
            KEY_PER_PAGE => self
                .query
                .set_per_page(unsigned(value).unwrap_or(DEFAULT_PER_PAGE)),
            KEY_SEARCH if self.capabilities().allows_global_search() => {
                self.query.set_search(text(value))
            }
            KEY_SEARCH => {}
            KEY_SORT => self.apply_sort(value),
            KEY_DIRECTION => self.apply_direction(value),
            KEY_GROUP => self.apply_group(value),
            KEY_GROUP_DIRECTION => self.apply_group_direction(value),
            KEY_TAB => {
                let tab = text(value);
                if tab.is_empty() {
                    self.query.set_tab(None);
                } else if self.capabilities().allows_tab_in(&tab, &self.defaults) {
                    self.query.set_tab(Some(tab));
                }
            }
            KEY_COLUMNS => self.query.set_visible_columns(Some(strings(value))),
            KEY_ORDER => self.apply_order(value),
            KEY_DENSITY => self
                .query
                .set_density(TableDensity::parse(&text(value)).or(self.query.density())),
            KEY_SELECTED => self.apply_selection(value),
            KEY_EXPANDED => self.apply_expanded(value),
            KEY_DETAILS => self.apply_details(value),
            _ => return false,
        }
        true
    }

    /// wire 上的筛选值与 URL 上的走同一条形状回解：同一个控件状态不会因为来路不同而变成字符串或布尔两种筛选值。形状来自 `defaults` 里那一维的默认值。
    pub(super) fn filter_value(&self, name: &str, value: &Value) -> Value {
        let shape = self.defaults.filter(name);
        match value {
            Value::String(raw) => decode_filter_value(raw, shape).unwrap_or(Value::Null),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .filter_map(|item| match item {
                        Value::String(raw) => decode_filter_value(raw, element_shape(shape)),
                        other => Some(other.clone()),
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// 列设置的上下移按钮只发意图 `{"$move": 列名, "by": -1 或 1}`，在应用时相对当前顺序挪一格，解析出的完整顺序写回 store；数组与 null 分别表示整份顺序与恢复声明顺序。
    fn apply_order(&mut self, value: &Value) {
        let declared = self.capabilities().clone();
        let current = self.query.column_order().unwrap_or_default().to_vec();
        match value {
            Value::Object(intent) => {
                let mut order = declared.order_columns(&current);
                let name = intent.get(COLUMN_MOVE).map(text).unwrap_or_default();
                let by = intent.get("by").and_then(Value::as_i64).unwrap_or(0);
                let Some(from) = order.iter().position(|column| *column == name) else {
                    return;
                };
                let to = from as i64 + by.signum();
                if to < 0 || to as usize >= order.len() || by == 0 {
                    return;
                }
                order.swap(from, to as usize);
                self.write_back(self.field_path(KEY_ORDER), order.clone());
                self.query.set_column_order(Some(order));
            }
            Value::Array(_) => {
                let order = declared.order_columns(&strings_in_order(value));
                self.query.set_column_order(Some(order));
            }
            _ => self.query.set_column_order(None),
        }
    }

    /// 列头只回传列名，三态循环在服务端算：浏览器不持有排序状态。
    fn apply_sort(&mut self, value: &Value) {
        let column = text(value);
        if column.is_empty() {
            self.query.set_sort(None);
        } else if self.capabilities().allows_sort_in(&column, &self.defaults) {
            self.query.toggle_sort(&column);
        }
    }

    fn apply_direction(&mut self, value: &Value) {
        let Some(column) = self.query.sort().map(|sort| sort.column().to_string()) else {
            return;
        };
        let Some(direction) = SortDirection::parse(&text(value)) else {
            return;
        };
        self.query.set_sort(Some(TableSort::new(column, direction)));
    }

    /// 分组来自下拉而不是列头，同名不循环：选中同一列仍是同一个分组，只有空值取消分组。
    fn apply_group(&mut self, value: &Value) {
        let column = text(value);
        if column.is_empty() {
            self.query.set_group(None);
            return;
        }
        if !self.capabilities().allows_group_in(&column, &self.defaults) {
            return;
        }
        let direction = self
            .query
            .group()
            .filter(|group| group.column() == column)
            .map_or(SortDirection::Ascending, TableGroup::direction);
        self.query
            .set_group(Some(TableGroup::new(column, direction)));
    }

    fn apply_group_direction(&mut self, value: &Value) {
        let Some(column) = self.query.group().map(|group| group.column().to_string()) else {
            return;
        };
        let Some(direction) = SortDirection::parse(&text(value)) else {
            return;
        };
        self.query
            .set_group(Some(TableGroup::new(column, direction)));
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn strings(value: &Value) -> BTreeSet<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(text)
            .filter(|item| !item.is_empty())
            .collect(),
        Value::Null => BTreeSet::new(),
        other => {
            let single = text(other);
            if single.is_empty() {
                BTreeSet::new()
            } else {
                BTreeSet::from([single])
            }
        }
    }
}

fn strings_in_order(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(text)
            .filter(|item| !item.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn unsigned(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .map(|number| number.min(u64::from(u32::MAX)) as u32)
}
