//! RangePicker 内置快捷预设：今日、昨日、近7天、近30天、本月、上月，及基于公历算术的区间求值与按钮渲染。

use super::civil::{self, CivilDate, CivilMonth};
use super::range::RangePicker;
use super::range_value::DateRange;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, view};

const RANGE_PRESETS: ElementKind = ElementKind::new("kxed-range-presets-sidebar");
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

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Today => "sdui-range-preset-today",
            Self::Yesterday => "sdui-range-preset-yesterday",
            Self::Last7Days => "sdui-range-preset-last-7-days",
            Self::Last30Days => "sdui-range-preset-last-30-days",
            Self::ThisMonth => "sdui-range-preset-this-month",
            Self::LastMonth => "sdui-range-preset-last-month",
        }
    }

    pub fn label(self, ctx: &ClosureCtx<'_>) -> String {
        ctx.sdui(self.label_key())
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

#[allow(clippy::too_many_arguments)]
pub(super) fn render_bar(
    picker: &RangePicker,
    ctx: &ClosureCtx<'_>,
    target: &str,
    current: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    if picker.presets.is_empty() {
        return;
    }
    let today = picker
        .reference_date
        .as_ref()
        .map(|date| date.get(ctx))
        .and_then(|text| CivilDate::parse(&text))
        .unwrap_or_else(civil::today);

    let buttons: Vec<(&'static str, AttrBag, String)> = picker
        .presets
        .iter()
        .map(|preset| {
            let resolved = preset.resolve(today);
            let value = resolved.to_value();
            let params = serde_json::json!([target, value]);
            let active = current == &resolved;
            let out_of_bounds = min
                .is_some_and(|lo| resolved.start.as_deref().is_some_and(|s| s < lo))
                || max.is_some_and(|hi| resolved.end.as_deref().is_some_and(|e| e > hi));
            let start_val = resolved.start.as_deref().unwrap_or("");
            let end_val = resolved.end.as_deref().unwrap_or("");
            let mut button = AttrBag::new()
                .attr("type", "button")
                .class(RANGE_PRESET.default_classes())
                .data("kxed-range-preset", preset.key())
                .data("kxed-range-value", &value)
                .data("start", start_val)
                .data("end", end_val)
                .data("livecell-click", crate::sdui::FIELD_SELECT)
                .data("livecell-params", params.to_string())
                .aria("pressed", if active { "true" } else { "false" })
                .attr("x-on:click", "open = false");
            if !interactive || out_of_bounds {
                button = button.boolean("disabled", true);
            }
            (preset.key(), button, preset.label(ctx))
        })
        .collect();

    sink.render(view! {
        <div class={RANGE_PRESETS.default_classes()} data-kxed-range-presets="">
            @for (key, button, label) in &buttons key=*key {
                <button ..button>{label}</button>
            }
        </div>
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::sdui::{RenderCtx, SchemaComponentExt};

    #[test]
    fn range_presets_render_localized_labels_and_start_end_attributes() {
        let picker = RangePicker::make("stay")
            .with_default_presets()
            .reference_date("2026-04-15");

        for (locale_tag, expected) in [
            (
                "en",
                [
                    "Today",
                    "Yesterday",
                    "Last 7 days",
                    "Last 30 days",
                    "This month",
                    "Last month",
                ],
            ),
            (
                "zh-CN",
                ["今日", "昨日", "近 7 天", "近 30 天", "本月", "上月"],
            ),
            (
                "hi",
                [
                    "आज",
                    "कल",
                    "पिछले 7 दिन",
                    "पिछले 30 दिन",
                    "इस महीने",
                    "पिछले महीने",
                ],
            ),
        ] {
            let locale = Locale::parse(locale_tag).unwrap();
            let page = RenderCtx::new("p", 0).with_locale(&locale, None);
            let ctx = ClosureCtx::empty().with_page_language(page);
            let html = picker.render_schema_to_string(&ctx);
            for label in expected {
                assert!(
                    html.contains(&format!("><!--kx:t-->{label}<!--/kx:t--></button>")),
                    "missing {locale_tag} label {label} in {html}"
                );
            }
            assert!(
                html.contains("data-start=\"2026-04-15\"")
                    && html.contains("data-end=\"2026-04-15\""),
                "preset button must carry data-start/data-end: {html}"
            );
            assert!(
                html.contains("data-start=\"2026-04-09\""),
                "last_7_days preset must carry resolved start: {html}"
            );
        }
    }
}
