//! 数值区间筛选器：上下界各占 `<key>_min` 与 `<key>_max`，渲染单行紧凑双输入与可选前后缀/单位。

use super::layout::filter_advanced_style;
use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::table::query::NumberRangeKey;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

pub struct NumberRangeFilter {
    key: String,
    label: Option<Closure<String>>,
    min_placeholder: Closure<String>,
    max_placeholder: Closure<String>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    integer: bool,
    step: Option<Closure<String>>,
    tier: FilterTier,
}

impl NumberRangeFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            min_placeholder: crate::sdui::i18n::msg("sdui-number-min-placeholder"),
            max_placeholder: crate::sdui::i18n::msg("sdui-number-max-placeholder"),
            prefix: None,
            suffix: None,
            integer: false,
            step: None,
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享数值区间键构造数值区间筛选器，自动对应 `<base>_min` 与 `<base>_max`。
    pub fn for_key(key: NumberRangeKey) -> Self {
        Self::make(key.base())
    }

    closure_builders! {
        label(label: String) => Some;
        min_placeholder(placeholder: String);
        max_placeholder(placeholder: String);
        prefix(prefix: String) => Some;
        suffix(suffix: String) => Some;
    }

    /// 区间单位别名（等价于 `suffix`），用于在起止输入框右侧显示如「元」「个」「次」。
    pub fn unit(self, unit: impl IntoClosure<String>) -> Self {
        self.suffix(unit)
    }

    pub fn integer(mut self) -> Self {
        self.integer = true;
        self
    }

    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = Some(step.into_closure());
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    pub fn min_key(&self) -> String {
        format!("{}_min", self.key)
    }

    pub fn max_key(&self) -> String {
        format!("{}_max", self.key)
    }

    fn bound_input(
        &self,
        filter: &PreparedFilter<'_>,
        key: &str,
        placeholder: &str,
        aria_label: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let ctx = filter.ctx();
        let prefix = self
            .prefix
            .as_ref()
            .map(|p| p.get(ctx))
            .filter(|text| !text.is_empty());
        let suffix = self
            .suffix
            .as_ref()
            .map(|s| s.get(ctx))
            .filter(|text| !text.is_empty());
        let step = self.step.as_ref().map(|s| s.get(ctx));
        let mut input_attrs = AttrBag::new()
            .class(ElementKind::INPUT.default_classes())
            .attr("type", "number")
            .attr("autocomplete", "off")
            .attr(
                "inputmode",
                if self.integer { "numeric" } else { "decimal" },
            )
            .attr("value", filter.text(key))
            .attr("placeholder", placeholder)
            .aria("label", aria_label);
        input_attrs = input_attrs.data("livecell-bind", filter.target(key));
        let default_step = if self.integer { "1" } else { "any" };
        input_attrs = input_attrs.attr("step", step.as_deref().unwrap_or(default_step));
        if let (Ok(min), Ok(max)) = (
            filter.text(&self.min_key()).trim().parse::<f64>(),
            filter.text(&self.max_key()).trim().parse::<f64>(),
        ) && min > max
        {
            input_attrs = input_attrs.aria("invalid", "true");
        }
        let prefix_ref = prefix.as_deref();
        let suffix_ref = suffix.as_deref();
        sink.render(crate::view! {
            <div class="kxed-input-wrap kxed-filter-number-box">
                @if let Some(p) = prefix_ref {
                    <span class="kxed-filter-number-affix">{p}</span>
                }
                <input ..&input_attrs>
                @if let Some(u) = suffix_ref {
                    <span class="kxed-filter-number-affix">{u}</span>
                }
            </div>
        });
    }
}

impl TableFilter for NumberRangeFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.min_key(), self.max_key()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => crate::sdui::schema::field::humanize(&self.key),
        }
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        push_style(sink, filter_advanced_style());
        let mut group_attrs = AttrBag::new().class("kxed-filter-number-range");
        if !filter.is_drafting() {
            // 两端按一组提交（见 `web/src/patterns/filter-bar/filter-form.ts`）。
            group_attrs = group_attrs.data("livecell-number-range", "");
        }
        let min_key = self.min_key();
        let max_key = self.max_key();
        let sep = filter.ctx().sdui("sdui-range-to");
        let field_label = TableFilter::label(self, filter.ctx());
        let min_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            let own = self.min_placeholder.get(filter.ctx());
            let placeholder = filter
                .placeholder(field_label.clone(), Some(own.clone()))
                .unwrap_or_default();
            let aria_label = bound_aria_label(&field_label, &own);
            self.bound_input(filter, &min_key, &placeholder, &aria_label, s);
        });
        let max_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            let own = self.max_placeholder.get(filter.ctx());
            let aria_label = bound_aria_label(&field_label, &own);
            self.bound_input(filter, &max_key, &own, &aria_label, s);
        });
        sink.render(crate::view! {
            <div ..&group_attrs>
                <div class="kxed-filter-number-range-inputs">
                    {&min_view}
                    <span class="kxed-number-range-separator" aria-hidden="true">{&sep}</span>
                    {&max_view}
                </div>
            </div>
        });
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let min = filter.text(&self.min_key());
        let max = filter.text(&self.max_key());
        let min = min.trim();
        let max = max.trim();
        match (min.is_empty(), max.is_empty()) {
            (true, true) => None,
            (false, true) => Some(format!(">= {min}")),
            (true, false) => Some(format!("<= {max}")),
            (false, false) => Some(format!("{min} ~ {max}")),
        }
    }
}

fn bound_aria_label(field_label: &str, bound: &str) -> String {
    let field_label = field_label.trim();
    let bound = bound.trim();
    match (field_label.is_empty(), bound.is_empty()) {
        (false, false) if field_label != bound => format!("{field_label} {bound}"),
        (false, _) => field_label.to_string(),
        (true, _) => bound.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::NumberRangeFilter;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::table::{FiltersLayout, MemoryRecords, Table, TableState, TextColumn};
    use serde_json::json;
    use std::sync::Arc;

    #[tokio::test]
    async fn number_range_bounds_include_field_label_in_aria_label() {
        let mut state = TableState::new("orders", Arc::new(MemoryRecords::new([json!({"id": 1})])));
        state.read_location("/orders", None);
        state.load().await;

        let html = Table::make(&state)
            .column(TextColumn::make("id"))
            .filters_layout(FiltersLayout::Query)
            .filter(NumberRangeFilter::make("amount").label("Amount"))
            .render_schema_to_string(&ClosureCtx::empty());
        assert!(html.contains("aria-label=\"Amount Min\""), "{html}");
        assert!(html.contains("aria-label=\"Amount Max\""), "{html}");
    }
}
