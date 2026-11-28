//! 日期区间筛选器：起止各占一个筛选键，`<key>_from` 与 `<key>_to`。两端都进 URL，区间比较由 `RecordSource` 完成。两端是服务端月历 `DatePicker`，与表单里的字段同一副外观。

use super::{PreparedFilter, TableFilter};
use crate::sdui::fields::DatePicker;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Schema};
use crate::sdui::{Html, HtmlDiv, HtmlSpan, ToHtml};

pub struct DateRangeFilter {
    key: String,
    label: Option<Closure<String>>,
    from_label: Closure<String>,
    to_label: Closure<String>,
}

impl DateRangeFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            from_label: crate::sdui::i18n::msg("sdui-date-from"),
            to_label: crate::sdui::i18n::msg("sdui-date-to"),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn labels(mut self, from: impl IntoClosure<String>, to: impl IntoClosure<String>) -> Self {
        self.from_label = from.into_closure();
        self.to_label = to.into_closure();
        self
    }

    pub fn start_key(&self) -> String {
        format!("{}_from", self.key)
    }

    pub fn end_key(&self) -> String {
        format!("{}_to", self.key)
    }

    fn bound(
        &self,
        filter: &PreparedFilter<'_>,
        key: &str,
        label: String,
        placeholder: Closure<String>,
    ) -> Html {
        let picker = DatePicker::make(filter.field_name(key))
            .calendar()
            .close_on_date_selection()
            .label(label)
            .hidden_label()
            .placeholder(placeholder)
            .value(filter.text(key));
        Schema::new().component(picker).render(filter.ctx())
    }
}

impl TableFilter for DateRangeFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.start_key(), self.end_key()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => self.key.clone(),
        }
    }

    fn control(&self, filter: &PreparedFilter<'_>) -> Html {
        let from = self.from_label.get(filter.ctx());
        let to = self.to_label.get(filter.ctx());
        HtmlDiv::new()
            .class("kxed-filter-date-range")
            .child(self.bound(
                filter,
                &self.start_key(),
                from,
                crate::sdui::i18n::msg("sdui-date-from-placeholder"),
            ))
            .child(
                HtmlSpan::new()
                    .class("kxed-date-range-separator")
                    .aria("hidden", "true")
                    .child(Html::text("~")),
            )
            .child(self.bound(
                filter,
                &self.end_key(),
                to,
                crate::sdui::i18n::msg("sdui-date-to-placeholder"),
            ))
            .to_html()
            .style(crate::sdui::style!(file: "assets/datetime.css"))
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let from = filter.text(&self.start_key());
        let to = filter.text(&self.end_key());
        if from.is_empty() && to.is_empty() {
            return None;
        }
        Some(format!("{from} -> {to}"))
    }
}
