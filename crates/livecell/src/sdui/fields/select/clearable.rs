//! `Select` 显式清空哨兵与提交解析辅助：区分「空提交不改」「显式清空」「设为新值」，防止局部编辑或批量弹窗中空值误清已有数据。

use serde_json::Value;

/// `Select::clear_action_option` 使用的标准显式清空哨兵值。
/// 与空字符串区分：未选择/留空提交表示「不修改」，选中该哨兵表示「显式清空」。
pub const CLEAR_ACTION_SENTINEL: &str = "__kxed_clear__";

/// 可显式清空下拉字段的提交语义：区分空提交不改、显式清空与设为新值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClearableChange {
    /// 字段缺失、为 `null` 或空白字符串：不修改现有值。
    Unchanged,
    /// 字段值为 `CLEAR_ACTION_SENTINEL`：显式清空现有值。
    Clear,
    /// 字段值为非空业务值（已去除首尾空白）：更新为新值。
    Set(String),
}

impl ClearableChange {
    /// 解析字符串形式提交值。
    pub fn parse(raw: Option<&str>) -> Self {
        let Some(text) = raw.map(str::trim) else {
            return Self::Unchanged;
        };
        if text.is_empty() {
            Self::Unchanged
        } else if text == CLEAR_ACTION_SENTINEL {
            Self::Clear
        } else {
            Self::Set(text.to_owned())
        }
    }

    /// 解析 JSON `Value` 形式提交值。
    pub fn from_value(value: Option<&Value>) -> Self {
        match value {
            None | Some(Value::Null) => Self::Unchanged,
            Some(Value::String(text)) => Self::parse(Some(text.as_str())),
            Some(Value::Number(num)) => Self::Set(num.to_string()),
            Some(Value::Bool(flag)) => Self::Set(flag.to_string()),
            Some(_) => Self::Unchanged,
        }
    }

    /// 从提交 JSON 对象中按字段名解析。
    pub fn from_field(data: &Value, field: &str) -> Self {
        Self::from_value(data.get(field))
    }

    /// 转为补丁语义：`None` 表示不改，`Some(None)` 表示清空，`Some(Some(v))` 表示设为新值。
    pub fn into_option(self) -> Option<Option<String>> {
        match self {
            Self::Unchanged => None,
            Self::Clear => Some(None),
            Self::Set(value) => Some(Some(value)),
        }
    }

    pub const fn is_unchanged(&self) -> bool {
        matches!(self, Self::Unchanged)
    }

    pub const fn is_clear(&self) -> bool {
        matches!(self, Self::Clear)
    }

    pub fn as_set(&self) -> Option<&str> {
        match self {
            Self::Set(value) => Some(value.as_str()),
            Self::Unchanged | Self::Clear => None,
        }
    }
}

impl super::Select {
    /// 在选项列表顶部插入一条标准显式清空哨兵项（值为 `CLEAR_ACTION_SENTINEL`）。
    /// 配合 `ClearableChange::parse` / `ClearableChange::from_field` 区分「留空不改」与「显式清空」，防止批量或局部编辑弹窗里空值误清已有数据。
    pub fn clear_action_option(mut self, label: impl crate::sdui::IntoClosure<String>) -> Self {
        self.clear_action_option = Some(label.into_closure());
        self.sync_option_values();
        self
    }

    /// 选项为空时在下拉面板中展示的引导提示（如「请先选择上级分组」）；未设置时展示默认空态。
    pub fn empty_options_message(mut self, message: impl crate::sdui::IntoClosure<String>) -> Self {
        self.empty_options_message = Some(message.into_closure());
        self
    }
}
