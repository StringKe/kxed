//! 表格控件事件到查询的映射。表名不完全相同一律 Ignored：一页多表时，`users` 的翻页
//! 绝不能落到 `users_archive` 上。

use super::{TableState, KEY_SELECTED, SELECT_PAGE, TABLE_FIELD_ROOT};
use crate::table::query::{SortDirection, TableGroup, TableSort, DEFAULT_PER_PAGE};
use crate::table::url::{
    decode_filter_value, element_shape, FILTER_PREFIX, KEY_COLUMNS, KEY_CURSOR, KEY_DIRECTION,
    KEY_GROUP, KEY_GROUP_DIRECTION, KEY_PAGE, KEY_PER_PAGE, KEY_SEARCH, KEY_SORT, SEARCH_PREFIX,
};
use crate::{ComponentEvent, ComponentOperation, EventContext};
use serde_json::Value;
use std::collections::BTreeSet;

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
    /// 事件是否被本表接下。凡是接下的事件都可能改变 URL 状态，
    /// 产品据此决定要不要调用 `TableState::sync_url`。
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Unchanged | Self::Reload)
    }
}

impl TableState {
    /// 应用一条事件。返回 `Reload` 时选中集合同时作废，否则批量动作会作用到
    /// 当前结果集里已经不存在的记录上；`keep_selection_on_reload` 关闭这条清空。
    pub fn apply_event(&mut self, event: &ComponentEvent) -> TableEvent {
        let ComponentOperation::Update { value } = &event.operation else {
            return TableEvent::Ignored;
        };
        let Some(key) = self.event_key(&event.target) else {
            return TableEvent::Ignored;
        };
        let before = self.query.clone();
        if !self.apply_key(key, value) {
            return TableEvent::Ignored;
        }
        if self.query.same_data(&before) {
            return TableEvent::Unchanged;
        }
        if self.deselect_on_reload {
            self.selection_stale = true;
        }
        TableEvent::Reload
    }

    /// 应用事件，需要时顺带取数。组件的 `event` 直接把事件转发到这里即可。
    pub async fn handle_event(&mut self, event: &ComponentEvent) -> TableEvent {
        let outcome = self.apply_event(event);
        if outcome == TableEvent::Reload {
            self.load().await;
        }
        outcome
    }

    /// 组件 `event` 的入口：在 `handle_event` 之外把全选意图在应用时解析出的 key 经 `EventContext::write_field`
    /// 写回选中路径。store 与快照里因此只有 key，重挂与跨节点重挂后新的 `TableState` 读回同一选中集合。
    pub async fn handle(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> TableEvent {
        let outcome = self.handle_event(event).await;
        if outcome.is_applied() && event.target == self.selected_target() {
            if let Some(keys) = self.selected_page() {
                context.write_field(self.selected_path(), Value::from(keys.to_vec()));
            }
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

    /// 未声明的搜索、排序、分组与筛选键仍算本表的事件，只是不改查询：返回 Unchanged，
    /// 既不报错也不把这个键写回 URL。
    fn apply_key(&mut self, key: &str, value: &Value) -> bool {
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
            KEY_COLUMNS => self.query.set_visible_columns(Some(strings(value))),
            KEY_SELECTED => self.apply_selection(value),
            _ => return false,
        }
        true
    }

    /// wire 上的筛选值与 URL 上的走同一条形状回解：同一个控件状态不会因为来路不同
    /// 而变成字符串或布尔两种筛选值。形状来自 `defaults` 里那一维的默认值。
    fn filter_value(&self, name: &str, value: &Value) -> Value {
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

    /// 选中路径上的更新重新启用选中集合。全选意图在这里取应用那一刻这一页的 key，勾选框写回的数组清掉它。
    fn apply_selection(&mut self, value: &Value) {
        self.selection_stale = false;
        let page = value
            .get(SELECT_PAGE)
            .is_some_and(|all| *all == Value::Bool(true));
        self.selected_page = page.then(|| {
            self.records()
                .iter()
                .map(|record| record.key().to_string())
                .collect()
        });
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

fn unsigned(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .map(|number| number.min(u64::from(u32::MAX)) as u32)
}
