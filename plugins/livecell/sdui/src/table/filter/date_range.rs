//! 日期区间筛选器：起止各占一个筛选键，`<key>_from` 与 `<key>_to`。两端都进 URL，
//! 区间比较由 `RecordSource` 完成，schema 层不带任何日历实现。

use super::{PreparedFilter, TableFilter};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlDiv, HtmlInput, ToHtml};

pub struct DateRangeFilter {
    key: String,
    label: Option<Closure<String>>,
    from_label: Closure<String>,
    to_label: Closure<String>,
    input_type: Closure<String>,
}

impl DateRangeFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            from_label: Closure::value("From".to_string()),
            to_label: Closure::value("To".to_string()),
            input_type: Closure::value("date".to_string()),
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

    /// 控件类型，默认 `date`。需要精确到分钟时改成 `datetime-local`。
    pub fn input_type(mut self, input_type: impl IntoClosure<String>) -> Self {
        self.input_type = input_type.into_closure();
        self
    }

    pub fn start_key(&self) -> String {
        format!("{}_from", self.key)
    }

    pub fn end_key(&self) -> String {
        format!("{}_to", self.key)
    }

    fn bound(&self, filter: &PreparedFilter<'_>, key: &str, label: &str) -> Html {
        HtmlInput::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::TEXT_INPUT.default_classes())
            .r#type(self.input_type.get(filter.ctx()))
            .value(filter.text(key))
            .aria("label", label)
            .data("livecell-model", filter.target(key))
            .data("livecell-events", "change")
            .data("livecell-debounce", "0")
            .to_html()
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
            .class(ElementKind::INPUT_WRAP.default_classes())
            .child(self.bound(filter, &self.start_key(), &from))
            .child(self.bound(filter, &self.end_key(), &to))
            .to_html()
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
