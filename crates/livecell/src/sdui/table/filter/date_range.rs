//! 日期区间筛选器：起止各占 `<key>_from` 与 `<key>_to`，内置业务快捷预设与行内一键清除，按展示时区半开区间 `[from, until+1d)` 语义暴露边界。

use super::date_preset::{
    next_day_ymd, parse_ymd, today_in_offset, DateRangeBounds, DateRangePreset,
};
use super::{PreparedFilter, TableFilter};
use crate::sdui::fields::DatePicker;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Schema};
use crate::sdui::table::query::TableQuery;
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlSpan, ToHtml};
use std::time::SystemTime;

pub struct DateRangeFilter {
    key: String,
    label: Option<Closure<String>>,
    from_label: Closure<String>,
    to_label: Closure<String>,
    presets: Vec<DateRangePreset>,
    tz_offset_minutes: i32,
    reference_date: Option<(i32, u32, u32)>,
}

impl DateRangeFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            from_label: crate::sdui::i18n::msg("sdui-date-from"),
            to_label: crate::sdui::i18n::msg("sdui-date-to"),
            presets: DateRangePreset::builtin().to_vec(),
            tz_offset_minutes: 0,
            reference_date: None,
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

    /// 自定义要展示的快捷预设列表。
    pub fn presets(mut self, presets: impl IntoIterator<Item = DateRangePreset>) -> Self {
        self.presets = presets.into_iter().collect();
        self
    }

    /// 关闭快捷预设条，只保留起止日期选择器。
    pub fn without_presets(mut self) -> Self {
        self.presets.clear();
        self
    }

    /// 设置展示时区相对 UTC 的分钟偏移（如东八区 `+480`），预设日期与半开区间时间戳均按此时区计算。
    pub fn timezone_offset_minutes(mut self, offset_minutes: i32) -> Self {
        self.tz_offset_minutes = offset_minutes.clamp(-12 * 60, 14 * 60);
        self
    }

    /// 固定「今日」参考日期，供服务端快照或确定性测试使用。
    pub fn reference_date(mut self, year: i32, month: u32, day: u32) -> Self {
        self.reference_date = Some((year, month, day));
        self
    }

    pub fn start_key(&self) -> String {
        format!("{}_from", self.key)
    }

    pub fn end_key(&self) -> String {
        format!("{}_to", self.key)
    }

    /// 从 `TableQuery` 解析半开区间 `[from, until+1d)` 语义，供数据源直接构造 `>= from AND < until_exclusive` 查询。
    pub fn bounds(&self, query: &TableQuery) -> DateRangeBounds {
        let read = |k: &str| {
            query
                .filter(k)
                .map(|v| crate::sdui::value::cell_text(Some(v)))
                .filter(|raw| parse_ymd(raw).is_some())
        };
        let from = read(&self.start_key());
        let until = read(&self.end_key());
        let until_exclusive = until.as_deref().and_then(next_day_ymd);
        DateRangeBounds {
            from,
            until,
            until_exclusive,
            tz_offset_minutes: self.tz_offset_minutes,
        }
    }

    fn today(&self) -> (i32, u32, u32) {
        self.reference_date
            .unwrap_or_else(|| today_in_offset(SystemTime::now(), self.tz_offset_minutes))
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

    fn presets_bar(&self, filter: &PreparedFilter<'_>) -> Option<Html> {
        if self.presets.is_empty() {
            return None;
        }
        let (y, m, d) = self.today();
        let locale = filter.ctx().locale().as_str();
        let start_key = self.start_key();
        let end_key = self.end_key();
        let cur_from = filter.text(&start_key);
        let cur_to = filter.text(&end_key);
        let mut bar = HtmlDiv::new()
            .class("kxed-date-range-presets")
            .role("group")
            .aria("label", self.label(filter.ctx()));
        for preset in &self.presets {
            let (from, until) = preset.resolve_on(y, m, d);
            let active = cur_from == from && cur_to == until;
            let url = filter.set_filters_url(&[(&start_key, &from), (&end_key, &until)]);
            let mut link = HtmlA::new()
                .class("kxed-date-range-preset")
                .href(url)
                .data("livecell-navigate", "")
                .data("preset", preset.key())
                .child(Html::text(preset.label(locale)));
            if active {
                link = link.data("kxed-active", "true").aria("current", "true");
            }
            bar = bar.child(link);
        }
        Some(bar.to_html())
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
        let mut inputs = HtmlDiv::new()
            .class("kxed-filter-date-range-inputs")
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
            ));
        if filter.is_active() {
            let clear_label = if filter
                .ctx()
                .locale()
                .as_str()
                .to_ascii_lowercase()
                .starts_with("zh")
            {
                "清除"
            } else {
                "Clear"
            };
            inputs = inputs.child(
                HtmlA::new()
                    .class("kxed-date-range-clear")
                    .href(filter.clear_url())
                    .data("livecell-navigate", "")
                    .aria(
                        "label",
                        format!("{clear_label} {}", self.label(filter.ctx())),
                    )
                    .child(Html::text(clear_label)),
            );
        }
        let mut root = HtmlDiv::new()
            .class("kxed-filter-date-range")
            .data("range-semantics", "half-open")
            .child(inputs);
        if let Some(presets) = self.presets_bar(filter) {
            root = root.child(presets);
        }
        root.to_html()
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
