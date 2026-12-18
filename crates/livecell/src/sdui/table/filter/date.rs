//! 单日筛选器：单个 `YYYY-MM-DD` 日期选择，底层复用 `DatePicker`。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::DatePicker;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Schema};
use crate::sdui::table::query::FilterKey;
use crate::sdui::RenderSink;

pub struct DateFilter {
    key: String,
    label: Option<Closure<String>>,
    placeholder: Option<Closure<String>>,
    tier: FilterTier,
}

impl DateFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            placeholder: None,
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享类型化筛选键构造单日筛选器，确保前后端键名一致。
    pub fn for_key(key: FilterKey) -> Self {
        Self::make(key.name())
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }
}

impl TableFilter for DateFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.key.clone()]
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

    fn placeholder_hint(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.placeholder.as_ref().map(|p| p.get(ctx))
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let ctx = filter.ctx();
        let own = self.placeholder_hint(ctx);
        let placeholder = filter
            .placeholder(TableFilter::label(self, ctx), own)
            .unwrap_or_else(|| ctx.sdui("sdui-date-pick"));
        let mut picker = DatePicker::make(filter.field_name(&self.key))
            .calendar()
            .close_on_date_selection()
            .label(TableFilter::label(self, ctx))
            .hidden_label()
            .placeholder(placeholder)
            .value(filter.text(&self.key));
        if !filter.is_drafting() {
            picker = picker.live_with(LiveBinding::new().on_change());
        }
        Schema::new().component(picker).render(ctx, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!(
            "{}: {summary}",
            TableFilter::label(self, filter.ctx())
        ))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let text = filter.text(&self.key);
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }
}
