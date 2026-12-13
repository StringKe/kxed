//! 表格顶部快捷标签页：支持角标计数、URL `?tab=` 同步、可选附加筛选条件与可选列集覆盖。
//! 切换标签重置分页，缺省保留用户当前筛选器，`reset_filters_on_switch` 时回到默认查询的筛选；附加筛选只在发给数据源时合并，切回其他标签自动解除。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use serde_json::Value;
use std::collections::BTreeMap;

/// 表格顶部单个筛选标签。
#[derive(Clone)]
pub struct TableTab {
    key: String,
    label: Closure<String>,
    badge: Option<Closure<String>>,
    filters: BTreeMap<String, Value>,
    columns: Option<Vec<String>>,
}

impl TableTab {
    pub fn make(key: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into_closure(),
            badge: None,
            filters: BTreeMap::new(),
            columns: None,
        }
    }

    /// 标签右侧角标文字；空串不渲染。
    pub fn badge(mut self, badge: impl IntoClosure<String>) -> Self {
        self.badge = Some(badge.into_closure());
        self
    }

    /// 标签右侧角标计数。
    pub fn badge_count(mut self, count: u64) -> Self {
        self.badge = Some(Closure::value(count.to_string()));
        self
    }

    /// 激活本标签时附加给数据源的筛选条件；不会覆盖或污染用户的其他筛选器。
    pub fn filter(mut self, name: impl Into<String>, value: Value) -> Self {
        self.filters.insert(name.into(), value);
        self
    }

    pub fn filters<K: Into<String>>(
        mut self,
        filters: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        self.filters
            .extend(filters.into_iter().map(|(k, v)| (k.into(), v)));
        self
    }

    /// 激活本标签时仅展示这组列（按声明顺序，同时尊重列自身 `visible` 与固定列排序）。
    pub fn columns(mut self, columns: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.columns = Some(columns.into_iter().map(Into::into).collect());
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    pub fn badge_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.badge
            .as_ref()
            .map(|badge| badge.get(ctx))
            .filter(|text| !text.is_empty())
    }

    pub const fn extra_filters(&self) -> &BTreeMap<String, Value> {
        &self.filters
    }

    pub fn column_names(&self) -> Option<&[String]> {
        self.columns.as_deref()
    }
}

/// 表格顶部的筛选标签组，渲染在工具条与查询表单上方。
#[derive(Clone)]
pub struct FilterTabs {
    tabs: Vec<TableTab>,
    default_tab: Option<String>,
    label: Closure<String>,
    reset_filters_on_switch: bool,
}

impl Default for FilterTabs {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterTabs {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            default_tab: None,
            label: crate::sdui::i18n::msg("sdui-table-filter-tabs"),
            reset_filters_on_switch: false,
        }
    }

    pub fn make(tabs: impl IntoIterator<Item = TableTab>) -> Self {
        Self::new().tabs(tabs)
    }

    pub fn tab(mut self, tab: TableTab) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = TableTab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// 指定缺省激活的标签键；未指定时默认取第一个标签。
    pub fn default_tab(mut self, key: impl Into<String>) -> Self {
        self.default_tab = Some(key.into());
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 切换到另一个标签时清空筛选、全局搜索与单列搜索；适合每个标签是独立数据范围（如按站点分 Tab）的列表。
    pub fn reset_filters_on_switch(mut self) -> Self {
        self.reset_filters_on_switch = true;
        self
    }

    pub const fn should_reset_filters_on_switch(&self) -> bool {
        self.reset_filters_on_switch
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn items(&self) -> &[TableTab] {
        &self.tabs
    }

    pub fn aria_label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    pub fn find(&self, key: &str) -> Option<&TableTab> {
        self.tabs.iter().find(|tab| tab.key == key)
    }

    pub fn default_key(&self) -> Option<&str> {
        self.default_tab
            .as_deref()
            .or_else(|| self.tabs.first().map(TableTab::key))
    }

    /// 按当前查询里的 `tab` 键解析激活标签；未指定或不在声明列表中时回落到默认标签。
    pub fn active(&self, current: Option<&str>) -> Option<&TableTab> {
        current
            .and_then(|key| self.find(key))
            .or_else(|| self.default_key().and_then(|key| self.find(key)))
    }

    /// 每个标签键到它的附加筛选（可为空），供 `TableState` 合并到数据源查询并识别已失效的标签键。
    pub fn tab_filters_map(&self) -> BTreeMap<String, BTreeMap<String, Value>> {
        self.tabs
            .iter()
            .map(|tab| (tab.key.clone(), tab.filters.clone()))
            .collect()
    }

    /// 所有标签附加筛选涉及的键，供能力声明放行给数据源。
    pub fn filter_keys(&self) -> Vec<String> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.filters.keys().cloned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::FilterTabs;
    use crate::sdui::schema::ClosureCtx;
    use crate::Locale;

    #[test]
    fn default_aria_label_follows_locale() {
        let tabs = FilterTabs::new();
        let zh = Locale::parse("zh-CN").unwrap();
        let en = Locale::parse("en").unwrap();
        assert_eq!(
            tabs.aria_label(&ClosureCtx::empty().with_language(&zh, None)),
            "筛选标签页"
        );
        assert_eq!(
            tabs.aria_label(&ClosureCtx::empty().with_language(&en, None)),
            "Filter tabs"
        );
    }
}
