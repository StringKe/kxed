//! TreeSelect 字段：已选值显示在触发器里，下拉面板里是一棵 `Tree`。
//! 选择、勾选、展开与搜索都是 `TreeState` 的服务端动作，字段值只由服务端按树里存在的 id 写回，浏览器不拼整组新值。

mod render;
#[cfg(test)]
mod tests;
mod value;

use crate::sdui::fields::autocomplete::listbox::picker_style;
use crate::sdui::schema::{
    field::Field, field_api::field_builders, Closure, ElementKind, IntoClosure,
};
use crate::sdui::tree::{tree_style, ShowChecked, TreeState};

pub struct TreeSelect {
    pub(super) field: Field,
    state: TreeState,
    strategy: ShowChecked,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
    show_line: Closure<bool>,
    empty_message: Closure<String>,
    no_match_message: Closure<String>,
}

impl TreeSelect {
    /// 单选、多选还是勾选多选由 `TreeState` 的 `multiple` 与 `checkable` 决定；字段值缺席时取状态里的默认选择。
    /// 构造时登记一条 `tree_select` 规则，只接受当前树里存在的 id。
    pub fn make(name: impl IntoClosure<String>, state: &TreeState) -> Self {
        let mut field = Field::new(name, ElementKind::TREE_SELECT);
        field.assets = std::mem::take(&mut field.assets).styles([picker_style(), tree_style()]);
        field.rules.push(value::known_ids_rule(state));
        Self {
            field,
            state: state.clone(),
            strategy: ShowChecked::default(),
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            show_line: Closure::value(false),
            empty_message: crate::sdui::i18n::msg("sdui-no-items"),
            no_match_message: crate::sdui::i18n::msg("sdui-no-matching-items"),
        }
    }

    /// 勾选多选时值里放哪些节点，只影响勾选模式。
    pub fn show_checked_strategy(mut self, strategy: ShowChecked) -> Self {
        self.strategy = strategy;
        self
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    pub fn with_lines(self) -> Self {
        self.with_lines_if(true)
    }

    pub fn with_lines_if(mut self, show: impl IntoClosure<bool>) -> Self {
        self.show_line = show.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    pub fn no_match_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.no_match_message = message.into_closure();
        self
    }
}

field_builders!(TreeSelect);
