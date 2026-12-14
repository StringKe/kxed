//! 查询表单与浮层筛选的草稿：控件先写进 `draft_<键>`，「查询」「应用」才把草稿并进查询，「重置」把筛选恢复成 `with_defaults` 的值。
//! 草稿只在 field store 与组件 state 里，不进 URL，重挂时 store 回放把草稿重新送回 `apply_event`。

use super::TableState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 表格筛选栏当前激活的编辑模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    #[default]
    Simple,
    Advanced,
}

impl FilterMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Advanced => "advanced",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "simple" => Some(Self::Simple),
            "advanced" => Some(Self::Advanced),
            _ => None,
        }
    }

    pub const fn is_advanced(self) -> bool {
        matches!(self, Self::Advanced)
    }
}

/// 草稿键的命名空间，完整路径形如 `$table.users.draft_status`。
pub const DRAFT_PREFIX: &str = "draft_";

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
        !self.drafts.is_empty()
    }

    /// 只收已声明的筛选键，浏览器因此不能借草稿在组件 state 里写任意键。
    fn apply_draft(&mut self, name: &str, value: &Value) {
        if self.capabilities().allows_filter(name) {
            self.drafts.insert(name.to_string(), value.clone());
        }
    }

    /// 把全部草稿并进查询。取值按 `defaults` 的形状回解，与控件直接写 `f_<键>` 得到同一种 JSON。
    pub fn submit_filters(&mut self) {
        for (name, value) in std::mem::take(&mut self.drafts) {
            let coerced = self.filter_value(&name, &value);
            self.query.set_filter(name.clone(), coerced);
            self.forget_draft(&name);
        }
        self.submit_condition_drafts();
    }

    /// 丢弃草稿并把筛选恢复成 `with_defaults` 的值。搜索词与排序不变，分页回到起点。
    pub fn reset_filters(&mut self) {
        for name in std::mem::take(&mut self.drafts).into_keys() {
            self.forget_draft(&name);
        }
        self.query.clear_filters();
        for (name, value) in self.defaults.filters().clone() {
            self.query.set_filter(name, value);
        }
        self.reset_condition_drafts();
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
        if self.apply_filter_rules_call(params) {
            return true;
        }
        match params.first().and_then(Value::as_str) {
            Some(FILTER_SUBMIT) => self.submit_filters(),
            Some(FILTER_RESET) => self.reset_filters(),
            _ => {}
        }
        true
    }

    /// `apply_key` 的草稿与展开分支。返回 false 表示键不属于这两类。
    pub(super) fn apply_draft_key(&mut self, key: &str, value: &Value) -> bool {
        if self.apply_filter_rule_key(key, value) {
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
}
