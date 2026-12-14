//! 日期区间筛选器：起止各占 `<key>_from` 与 `<key>_to`，内置业务快捷预设与行内一键清除，按展示时区半开区间 `[from, until+1d)` 语义暴露边界。

use super::date_preset::{
    next_day_ymd, parse_ymd, today_in_iana, today_in_offset, DateRangeBounds, DateRangePreset,
};
use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::DatePicker;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Schema};
use crate::sdui::table::query::TableQuery;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};
use std::time::SystemTime;

pub struct DateRangeFilter {
    key: String,
    label: Option<Closure<String>>,
    from_label: Closure<String>,
    to_label: Closure<String>,
    presets: Vec<DateRangePreset>,
    tz_offset_minutes: i32,
    explicit_offset: bool,
    iana_timezone: Option<String>,
    reference_date: Option<(i32, u32, u32)>,
    tier: FilterTier,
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
            explicit_offset: false,
            iana_timezone: None,
            reference_date: None,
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
        self.explicit_offset = true;
        self.iana_timezone = None;
        self
    }

    /// 指定 IANA 时区标识（支持夏令时与非整点偏移，如 `America/New_York`、`Asia/Kolkata`）。
    pub fn time_zone(mut self, iana: impl Into<String>) -> Self {
        self.iana_timezone = Some(iana.into());
        self.explicit_offset = false;
        self
    }

    /// 跟随当前 `ViewerTimezone::current()` 计算「今日/近7天」预设与 UTC 半开区间。
    pub fn viewer_time_zone(mut self) -> Self {
        self.iana_timezone = None;
        self.explicit_offset = false;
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
            iana_timezone: self.active_iana(),
        }
    }

    fn active_iana(&self) -> Option<String> {
        if self.explicit_offset {
            return None;
        }
        if let Some(iana) = &self.iana_timezone {
            return Some(iana.clone());
        }
        crate::sdui::time::current_viewer_tz_name()
    }

    fn today(&self) -> (i32, u32, u32) {
        if let Some(date) = self.reference_date {
            return date;
        }
        if let Some(iana) = self.active_iana() {
            if let Some(date) = today_in_iana(SystemTime::now(), &iana) {
                return date;
            }
        }
        today_in_offset(SystemTime::now(), self.tz_offset_minutes)
    }

    fn bound(
        &self,
        filter: &PreparedFilter<'_>,
        key: &str,
        label: String,
        placeholder: Closure<String>,
        sink: &mut RenderSink<'_>,
    ) {
        let picker = DatePicker::make(filter.field_name(key))
            .calendar()
            .close_on_date_selection()
            .label(label)
            .hidden_label()
            .placeholder(placeholder)
            .value(filter.text(key));
        // 面板排布没有提交按钮：选定日期就要回传，否则值只停在浏览器里。草稿排布由「查询」「应用」统一提交。
        let picker = if filter.is_drafting() {
            picker
        } else {
            picker.live_with(LiveBinding::new().on_change())
        };
        Schema::new().component(picker).render(filter.ctx(), sink);
    }

    fn write_presets_bar(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        if self.presets.is_empty() {
            return;
        }
        let (y, m, d) = self.today();
        let ctx = filter.ctx();
        let start_key = self.start_key();
        let end_key = self.end_key();
        let cur_from = filter.text(&start_key);
        let cur_to = filter.text(&end_key);
        let bar_attrs = AttrBag::new()
            .class("kxed-date-range-presets")
            .role("group")
            .aria("label", self.label(ctx));
        let items: Vec<(AttrBag, String)> = self
            .presets
            .iter()
            .map(|preset| {
                let (from, until) = preset.resolve_on(y, m, d);
                let active = cur_from == from && cur_to == until;
                let url = filter.set_filters_url(&[(&start_key, &from), (&end_key, &until)]);
                let mut link_attrs = AttrBag::new()
                    .class("kxed-date-range-preset")
                    .attr("href", url)
                    .data("livecell-navigate", "")
                    .data("preset", preset.key());
                if active {
                    link_attrs = link_attrs
                        .data("kxed-active", "true")
                        .aria("current", "true");
                }
                (link_attrs, ctx.sdui(preset.i18n_key()))
            })
            .collect();
        sink.render(crate::view! {
            <div ..&bar_attrs>
                @for (idx, (link_attrs, label)) in items.iter().enumerate() key=idx {
                    <a ..link_attrs>{label}</a>
                }
            </div>
        });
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

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        push_style(sink, crate::sdui::style!(file: "assets/datetime.css"));
        let from = self.from_label.get(filter.ctx());
        let to = self.to_label.get(filter.ctx());
        let root_attrs = AttrBag::new()
            .class("kxed-filter-date-range")
            .data("range-semantics", "half-open");
        let start_key = self.start_key();
        let end_key = self.end_key();
        let clear_info = filter.is_active().then(|| {
            let clear_label = filter.ctx().sdui("sdui-clear");
            let clear_attrs = AttrBag::new()
                .class("kxed-date-range-clear")
                .attr("href", filter.clear_url())
                .data("livecell-navigate", "")
                .aria(
                    "label",
                    format!("{clear_label} {}", self.label(filter.ctx())),
                );
            (clear_attrs, clear_label)
        });
        let clear_ref = clear_info.as_ref();
        let from_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.bound(
                filter,
                &start_key,
                from.clone(),
                crate::sdui::i18n::msg("sdui-date-from-placeholder"),
                s,
            );
        });
        let to_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.bound(
                filter,
                &end_key,
                to.clone(),
                crate::sdui::i18n::msg("sdui-date-to-placeholder"),
                s,
            );
        });
        let presets_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_presets_bar(filter, s);
        });
        sink.render(crate::view! {
            <div ..&root_attrs>
                <div class="kxed-filter-date-range-inputs">
                    {&from_view}
                    <span class="kxed-date-range-separator" aria-hidden="true">"~"</span>
                    {&to_view}
                    @if let Some((clear_attrs, clear_label)) = clear_ref {
                        <a ..clear_attrs>{clear_label}</a>
                    }
                </div>
                {&presets_view}
            </div>
        });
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
