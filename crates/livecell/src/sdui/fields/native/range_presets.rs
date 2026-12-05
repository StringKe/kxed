//! RangePicker 内置快捷预设：今日、昨日、近7天、近30天、本月、上月，及基于公历算术的区间求值与按钮渲染。

use super::civil::{self, CivilDate, CivilMonth};
use super::range::RangePicker;
use super::range_value::DateRange;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{Html, HtmlButton, HtmlDiv, ToHtml};

const RANGE_PRESETS: ElementKind = ElementKind::new("kxed-range-presets");
const RANGE_PRESET: ElementKind = ElementKind::new("kxed-range-preset");

/// RangePicker 内置快捷日期区间预设。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangePreset {
    Today,
    Yesterday,
    Last7Days,
    Last30Days,
    ThisMonth,
    LastMonth,
}

impl RangePreset {
    pub const ALL: [Self; 6] = [
        Self::Today,
        Self::Yesterday,
        Self::Last7Days,
        Self::Last30Days,
        Self::ThisMonth,
        Self::LastMonth,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Yesterday => "yesterday",
            Self::Last7Days => "last_7_days",
            Self::Last30Days => "last_30_days",
            Self::ThisMonth => "this_month",
            Self::LastMonth => "last_month",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Today => "今日",
            Self::Yesterday => "昨日",
            Self::Last7Days => "近7天",
            Self::Last30Days => "近30天",
            Self::ThisMonth => "本月",
            Self::LastMonth => "上月",
        }
    }

    pub(super) fn resolve(self, today: CivilDate) -> DateRange {
        match self {
            Self::Today => {
                let iso = today.iso();
                DateRange::new(iso.clone(), iso)
            }
            Self::Yesterday => {
                let day = today.shift_days(-1).iso();
                DateRange::new(day.clone(), day)
            }
            Self::Last7Days => DateRange::new(today.shift_days(-6).iso(), today.iso()),
            Self::Last30Days => DateRange::new(today.shift_days(-29).iso(), today.iso()),
            Self::ThisMonth => {
                let month = CivilMonth::of(today);
                let start = month.day(1).unwrap_or(today).iso();
                let end = month.day(month.length()).unwrap_or(today).iso();
                DateRange::new(start, end)
            }
            Self::LastMonth => {
                let prev = CivilMonth::from_ordinal(CivilMonth::of(today).ordinal() - 1);
                let start = prev.day(1).unwrap_or(today).iso();
                let end = prev.day(prev.length()).unwrap_or(today).iso();
                DateRange::new(start, end)
            }
        }
    }

    /// 以指定参考日期（`YYYY-MM-DD`）求值对应预设区间。
    pub fn resolve_iso(self, today: &str) -> Option<DateRange> {
        Some(self.resolve(CivilDate::parse(today)?))
    }
}

impl RangePicker {
    /// 启用全部内置快捷预设（今日/昨日/近7天/近30天/本月/上月）并开启行内一键清除按钮。
    pub fn with_default_presets(self) -> Self {
        self.presets(RangePreset::ALL).clearable()
    }

    /// 配置展示的快捷预设列表。
    pub fn presets(mut self, presets: impl IntoIterator<Item = RangePreset>) -> Self {
        self.presets = presets.into_iter().collect();
        self
    }

    /// 指定预设计算的参考「今日」日期（`YYYY-MM-DD`），缺省取 UTC 当天。
    pub fn reference_date(mut self, date: impl IntoClosure<String>) -> Self {
        self.reference_date = Some(date.into_closure());
        self
    }
}

pub(super) fn render_bar(
    picker: &RangePicker,
    ctx: &ClosureCtx<'_>,
    target: &str,
    current: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
) -> Option<Html> {
    if picker.presets.is_empty() {
        return None;
    }
    let today = picker
        .reference_date
        .as_ref()
        .map(|date| date.get(ctx))
        .and_then(|text| CivilDate::parse(&text))
        .unwrap_or_else(civil::today_utc);

    let buttons = picker.presets.iter().map(|preset| {
        let resolved = preset.resolve(today);
        let value = resolved.to_value();
        let params = serde_json::json!([target, value]);
        let active = current == &resolved;
        let out_of_bounds = min.is_some_and(|lo| resolved.start.as_deref().is_some_and(|s| s < lo))
            || max.is_some_and(|hi| resolved.end.as_deref().is_some_and(|e| e > hi));
        let mut button = HtmlButton::new()
            .r#type("button")
            .class(RANGE_PRESET.default_classes())
            .data("kxed-range-preset", preset.key())
            .data("kxed-range-value", &value)
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", params.to_string())
            .aria("pressed", if active { "true" } else { "false" })
            .attr("x-on:click", "open = false")
            .child(Html::text(preset.label()));
        if !interactive || out_of_bounds {
            button = button.disabled();
        }
        button.to_html()
    });

    Some(
        HtmlDiv::new()
            .class(RANGE_PRESETS.default_classes())
            .data("kxed-range-presets", "")
            .children(buttons)
            .to_html(),
    )
}
