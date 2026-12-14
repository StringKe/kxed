//! 自定义筛选器：收一个 Schema，任意字段组合都能当筛选器用。`make` 的字段名由产品用 `TableState::filter_path` 取，改动即生效；`bound` 按排布取字段名，查询表单与浮层里绑到草稿。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::{RenderSink, Schema};
use std::sync::Arc;

type Build = Arc<dyn Fn(&PreparedFilter<'_>) -> Schema + Send + Sync>;

enum Source {
    Fixed(SchemaSource),
    Bound(Build),
}

pub struct CustomFilter {
    keys: Vec<String>,
    label: Closure<String>,
    source: Source,
    indicator: Option<Closure<String>>,
    tier: FilterTier,
}

impl CustomFilter {
    /// `keys` 是这组字段占用的筛选键，指示条上的清除按钮按它们一次清干净。
    pub fn make(
        label: impl IntoClosure<String>,
        keys: impl IntoIterator<Item = impl Into<String>>,
        schema: impl IntoSchema,
    ) -> Self {
        Self::with_source(label, keys, Source::Fixed(schema.into_schema()))
    }

    /// 每次渲染用当前排布的 `PreparedFilter` 构造字段：字段名取 `PreparedFilter::field_name`，面板里直接写筛选，`QueryFilter` 与 `LightFilter` 里写草稿，提交才进查询，重置一并清掉。
    /// 面板没有提交按钮，`is_drafting()` 为假时字段须自己回传（如 `live_with(LiveBinding::new().on_change())`），否则改动进不了查询。
    pub fn bound(
        label: impl IntoClosure<String>,
        keys: impl IntoIterator<Item = impl Into<String>>,
        build: impl Fn(&PreparedFilter<'_>) -> Schema + Send + Sync + 'static,
    ) -> Self {
        Self::with_source(label, keys, Source::Bound(Arc::new(build)))
    }

    fn with_source(
        label: impl IntoClosure<String>,
        keys: impl IntoIterator<Item = impl Into<String>>,
        source: Source,
    ) -> Self {
        Self {
            keys: keys.into_iter().map(Into::into).collect(),
            label: label.into_closure(),
            source,
            indicator: None,
            tier: FilterTier::Basic,
        }
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    /// 自定义指示文字。不设置时按各维当前值拼出来。
    pub fn indicator(mut self, indicator: impl IntoClosure<String>) -> Self {
        self.indicator = Some(indicator.into_closure());
        self
    }
}

impl TableFilter for CustomFilter {
    fn keys(&self) -> Vec<String> {
        self.keys.clone()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let ctx = filter.ctx();
        let schema = match &self.source {
            Source::Fixed(schema) => schema.get(ctx),
            Source::Bound(build) => build(filter),
        };
        schema.render(ctx, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        if !filter.is_active() {
            return None;
        }
        if let Some(indicator) = &self.indicator {
            let text = indicator.get(filter.ctx());
            return (!text.is_empty()).then_some(text);
        }
        let values: Vec<String> = self
            .keys
            .iter()
            .map(|key| filter.text(key))
            .filter(|text| !text.is_empty())
            .collect();
        Some(format!(
            "{}: {}",
            self.label.get(filter.ctx()),
            values.join(", ")
        ))
    }
}
