//! 查询表单与浮层筛选的草稿：控件先写进 `draft_<键>`，「查询」「应用」才把草稿并进查询，「重置」把筛选恢复成 `with_defaults` 的值。
//! 草稿只在 field store 与组件 state 里，不进 URL，重挂时 store 回放把草稿重新送回 `apply_event`。

use super::TableState;
use crate::sdui::table::url::KEY_SEARCH;
use serde_json::Value;
use std::collections::BTreeSet;

/// 草稿键的命名空间，完整路径形如 `$table.users.draft_status`。
pub const DRAFT_PREFIX: &str = "draft_";

/// 查询卡片首格关键字搜索的草稿键，完整路径形如 `$table.users.draft_search`。
pub const DRAFT_SEARCH: &str = "draft_search";

/// 复合前置条件格当前激活维度索引的 field 前缀，完整路径形如 `$table.users.composite_keyword`。
pub const COMPOSITE_PREFIX: &str = "composite_";

/// 查询表单展开与收起的 field 键，取值是绝对的布尔值而不是切换意图，回放多少次结论都一样。
pub const KEY_FILTERS_OPEN: &str = "filters_open";

/// 提交与重置的动作段，完整目标形如 `$table.users.$filters`，参数是 `["submit"]` 或 `["reset"]`。
/// 它不是 `field:` 更新，store 与快照里因此不留下会在重挂时再执行一次的意图。
pub const FILTERS_SEGMENT: &str = "$filters";
pub const FILTER_SUBMIT: &str = "submit";
pub const FILTER_RESET: &str = "reset";

impl TableState {
    pub fn draft_path(&self, name: &str) -> String {
        self.field_path(&format!("{DRAFT_PREFIX}{name}"))
    }

    pub fn draft_target(&self, name: &str) -> String {
        format!("field:{}", self.draft_path(name))
    }

    pub fn draft_search_path(&self) -> String {
        self.field_path(DRAFT_SEARCH)
    }

    pub fn draft_search_target(&self) -> String {
        self.field_target(DRAFT_SEARCH)
    }

    /// 供查询卡片首格搜索框显示：存在草稿时显示草稿词，否则回落到已生效的全局搜索词。
    pub fn effective_search(&self) -> &str {
        self.draft_search
            .as_deref()
            .unwrap_or_else(|| self.query.search())
    }

    pub fn composite_dim_path(&self, id: &str) -> String {
        self.field_path(&format!("{COMPOSITE_PREFIX}{id}"))
    }

    pub fn composite_dim_target(&self, id: &str) -> String {
        format!("field:{}", self.composite_dim_path(id))
    }

    pub fn composite_dim(&self, id: &str) -> Option<usize> {
        self.composite_dims.get(id).copied()
    }

    pub fn filters_open_target(&self) -> String {
        self.field_target(KEY_FILTERS_OPEN)
    }

    /// 提交与重置按钮的 wire 目标。
    pub fn filters_action(&self) -> String {
        format!("{}.{}", self.field_root(), FILTERS_SEGMENT)
    }

    /// 查询表单是否展开了折叠的筛选项。
    pub const fn is_filters_open(&self) -> bool {
        self.filters_open
    }

    /// 某一维筛选的草稿。`Some(Null)` 表示用户把这一维改成了空，与「没动过」不同。
    pub fn filter_draft(&self, name: &str) -> Option<&Value> {
        self.drafts.get(name)
    }

    pub fn has_drafts(&self) -> bool {
        !self.drafts.is_empty() || self.draft_search.is_some()
    }

    /// 一维筛选被直接写入：它的草稿作废；复合条件格里同组的其他维度退出查询，切了维度再填值不会与旧条件叠加。
    pub(super) fn supersede(&mut self, name: &str) {
        self.drafts.remove(name);
        if self.query.filter(name).is_none() {
            return;
        }
        for sibling in self.capabilities().composite_siblings(name) {
            if self.query.filter(&sibling).is_some() {
                self.query.clear_filter(&sibling);
                self.pending_writes
                    .push((self.filter_path(&sibling), Value::Null));
            }
        }
    }

    /// 只收已声明的筛选键，浏览器因此不能借草稿在组件 state 里写任意键。
    fn apply_draft(&mut self, name: &str, value: &Value) {
        if self.capabilities().allows_filter(name) {
            self.drafts.insert(name.to_string(), value.clone());
        }
    }

    /// 把全部草稿并进查询。取值按 `defaults` 的形状回解，与控件直接写 `f_<键>` 得到同一种 JSON。
    pub fn submit_filters(&mut self) {
        self.missing_filter_ref = false;
        for (name, value) in std::mem::take(&mut self.drafts) {
            let coerced = self.filter_value(&name, &value);
            self.query.set_filter(name.clone(), coerced);
            self.forget_draft(&name);
        }
        if let Some(search) = self.draft_search.take() {
            if search != self.query.search() {
                self.query.set_search(search);
            }
            self.pending_writes
                .push((self.draft_search_path(), Value::Null));
        }
    }

    /// 将分页游标归位到第 1 页（常用于切换维度范围后避免停留在旧范围的后续页码）。
    pub fn reset_page(&mut self) {
        self.query.set_page(1);
    }

    /// 丢弃草稿并把筛选恢复成 `with_defaults` 的值（包含查询卡片首格搜索词），排序恢复默认，分页回到起点。
    pub fn reset_filters(&mut self) {
        self.missing_filter_ref = false;
        for name in std::mem::take(&mut self.drafts).into_keys() {
            self.forget_draft(&name);
        }
        if self.draft_search.take().is_some() {
            self.pending_writes
                .push((self.draft_search_path(), Value::Null));
        }
        for group_id in std::mem::take(&mut self.composite_dims).into_keys() {
            self.pending_writes
                .push((self.composite_dim_path(&group_id), Value::Null));
        }
        let touched: BTreeSet<String> = self
            .query
            .filters()
            .keys()
            .chain(self.defaults.filters().keys())
            .cloned()
            .collect();
        self.query.clear_filters();
        for (name, value) in self.defaults.filters().clone() {
            self.query.set_filter(name, value);
        }
        // 即时排布的控件把值直接写在 store 的 `f_<键>` 与 `search` 里，不一起改写，重挂回放会把重置掉的条件带回来。
        for name in touched {
            let value = self.query.filter(&name).cloned().unwrap_or(Value::Null);
            self.pending_writes.push((self.filter_path(&name), value));
        }
        let default_search = self.defaults.search().to_owned();
        if self.query.search() != default_search {
            self.pending_writes
                .push((self.field_path(KEY_SEARCH), default_search.clone().into()));
            self.query.set_search(default_search);
        }
        self.query.set_sorts(self.defaults.sorts().to_vec());
        self.query.sync_default_sort_disabled(&self.defaults);
    }

    /// 不取数的调用方（独立筛选区）自己把应用时解析出的写回交给 `EventCtx::write_field`。
    pub(crate) fn take_writes(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.pending_writes)
    }

    /// 草稿并进查询或被丢弃之后，store 里的该项草稿也要清掉，否则重挂回放会把它带回来。
    fn forget_draft(&mut self, name: &str) {
        let path = self.draft_path(name);
        self.pending_writes.push((path, Value::Null));
    }

    /// 本表的提交与重置动作。目标不是本表的动作时返回 false，未知参数按已接下但不改查询处理。
    pub(super) fn apply_filters_call(&mut self, target: &str, params: &[Value]) -> bool {
        if target != self.filters_action() {
            return false;
        }
        match params.first().and_then(Value::as_str) {
            Some(FILTER_SUBMIT) => self.submit_filters(),
            Some(FILTER_RESET) => self.reset_filters(),
            _ => {}
        }
        true
    }

    /// `apply_key` 的草稿、复合维度与展开分支。返回 false 表示键不属于这几类。
    pub(super) fn apply_draft_key(&mut self, key: &str, value: &Value) -> bool {
        if key == DRAFT_SEARCH {
            if self.capabilities().allows_global_search() {
                // 提交与重置写回的 null 表示草稿已清空；回放到重挂后的状态不能把它当成用户清空了搜索框。
                // 提交与重置写回的 null 表示草稿已清空；回放到重挂后的状态不能把它当成用户清空了搜索框。
                self.draft_search = (!value.is_null()).then(|| draft_text(value));
            }
            return true;
        }
        if let Some(group_id) = key.strip_prefix(COMPOSITE_PREFIX) {
            self.apply_composite_dim(group_id, value);
            return true;
        }
        if let Some(name) = key.strip_prefix(DRAFT_PREFIX) {
            self.apply_draft(name, value);
            return true;
        }
        if key == KEY_FILTERS_OPEN {
            self.filters_open = crate::sdui::value::is_truthy(Some(value));
            return true;
        }
        false
    }

    fn apply_composite_dim(&mut self, group_id: &str, value: &Value) {
        let Some(index) = parse_dim_index(value) else {
            return;
        };
        let Some(option_keys) = self
            .capabilities()
            .composite_option_keys(group_id)
            .map(|keys| keys.to_vec())
        else {
            return;
        };
        if index >= option_keys.len() {
            return;
        }
        self.composite_dims.insert(group_id.to_owned(), index);
        for (idx, keys) in option_keys.into_iter().enumerate() {
            if idx == index {
                continue;
            }
            for sibling in keys {
                self.drafts.insert(sibling.clone(), Value::Null);
                self.forget_draft(&sibling);
            }
        }
    }
}

fn draft_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn parse_dim_index(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|n| usize::try_from(n).ok()),
        Value::String(text) => text.trim().parse::<usize>().ok(),
        _ => None,
    }
}
