//! 数值区间筛选器：上下界各占 `<key>_min` 与 `<key>_max`，渲染双 `NumberInput` 与行内清除链接。

use super::layout::filter_advanced_style;
use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::NumberInput;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Schema};
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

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

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn min_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.min_placeholder = placeholder.into_closure();
        self
    }

    pub fn max_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.max_placeholder = placeholder.into_closure();
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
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
        placeholder: Closure<String>,
        sink: &mut RenderSink<'_>,
    ) {
        let ctx = filter.ctx();
        let label = placeholder.get(ctx);
        let mut input = NumberInput::make(filter.field_name(key))
            .label(label)
            .hidden_label()
            .placeholder(placeholder)
            .value(filter.text(key));
        if self.integer {
            input = input.integer();
        }
        if let Some(step) = &self.step {
            input = input.step(step.clone());
        }
        if let Some(prefix) = &self.prefix {
            input = input.prefix(prefix.clone());
        }
        if let Some(suffix) = &self.suffix {
            input = input.suffix(suffix.clone());
        }
        if !filter.is_drafting() {
            input = input.live_with(LiveBinding::new().on_change());
        }
        Schema::new().component(input).render(ctx, sink);
    }
}

impl TableFilter for NumberRangeFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.min_key(), self.max_key()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => self.key.clone(),
        }
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        push_style(sink, filter_advanced_style());
        let min_key = self.min_key();
        let max_key = self.max_key();
        let clear_info = filter.is_active().then(|| {
            let clear_label = filter.ctx().sdui("sdui-clear");
            let clear_attrs = AttrBag::new()
                .class("kxed-number-range-clear")
                .attr("href", filter.clear_url())
                .data("livecell-navigate", "")
                .aria(
                    "label",
                    format!("{clear_label} {}", self.label(filter.ctx())),
                );
            (clear_attrs, clear_label)
        });
        let clear_ref = clear_info.as_ref();
        let min_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.bound_input(filter, &min_key, self.min_placeholder.clone(), s);
        });
        let max_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.bound_input(filter, &max_key, self.max_placeholder.clone(), s);
        });
        sink.render(crate::view! {
            <div class="kxed-filter-number-range">
                <div class="kxed-filter-number-range-inputs">
                    {&min_view}
                    <span class="kxed-number-range-separator" aria-hidden="true">"~"</span>
                    {&max_view}
                    @if let Some((clear_attrs, clear_label)) = clear_ref {
                        <a ..clear_attrs>{clear_label}</a>
                    }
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
