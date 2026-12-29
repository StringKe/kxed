//! 自定义筛选器：收一个 Schema，任意字段组合都能当筛选器用。`make` 的字段名由产品用 `TableState::filter_path` 取；`bound` 按排布取字段名，查询表单、浮层与高级面板里绑到草稿。即时排布里字段一 change 就生效。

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

    /// 每次渲染用当前排布的 `PreparedFilter` 构造字段：字段名取 `PreparedFilter::field_name`。
    /// `is_drafting()` 为假（折叠面板、顶部筛选栏主行）时直接写筛选，字段不用自己声明回传；为真时写草稿，提交才进查询，重置一并清掉。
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

    // `make` 的固定 schema 只有 `f_<键>` 一份字段名，再渲染一份会重名。
    fn has_draft(&self) -> bool {
        matches!(self.source, Source::Bound(_))
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let ctx = filter.ctx();
        let schema = match &self.source {
            Source::Fixed(schema) => schema.get(ctx),
            Source::Bound(build) => build(filter),
        };
        if filter.is_drafting() {
            schema.render(ctx, sink);
            return;
        }
        // 即时排布没有提交按钮，产品的字段又不一定声明了回传：change 冒泡到这一层发一次空参数的动作，延迟绑定的值随它送达。
        let action = serde_json::json!({
            "method": filter.filters_action(),
            "params": [],
            "metadata": {},
        })
        .to_string();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| schema.render(ctx, s));
        sink.render(crate::view! {
            <div class="kxed-filter-custom" data-livecell-on-change={&action}>{&body}</div>
        });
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
