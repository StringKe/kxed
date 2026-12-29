//! RangePicker 的自定义区间月历浮层：首屏由服务端渲染当月网格，浏览器 `dateRangePlugin` 支持纯前端翻月与两次点选区间高亮。

use super::calendar::icons;
use super::civil::{self, CivilDate, CivilMonth};
use super::picker_input::{DATE_INPUT_PLACEHOLDER, DATE_INPUT_TEXT, tab_stop, tabindex};
use super::range_value::DateRange;
use crate::sdui::fields::autocomplete::listbox::popover_motion;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};

const RANGE_CALENDAR: ElementKind = ElementKind::new("kxed-calendar kxed-range-calendar");

const WEEKDAYS: [&str; 7] = [
    "sdui-weekday-sun",
    "sdui-weekday-mon",
    "sdui-weekday-tue",
    "sdui-weekday-wed",
    "sdui-weekday-thu",
    "sdui-weekday-fri",
    "sdui-weekday-sat",
];
const MONTHS: [&str; 12] = [
    "sdui-month-january",
    "sdui-month-february",
    "sdui-month-march",
    "sdui-month-april",
    "sdui-month-may",
    "sdui-month-june",
    "sdui-month-july",
    "sdui-month-august",
    "sdui-month-september",
    "sdui-month-october",
    "sdui-month-november",
    "sdui-month-december",
];

pub(crate) fn month_key(month: CivilMonth) -> String {
    format!("{:04}-{:02}", month.year, month.month)
}

pub(crate) fn calendar_popover_motion(attrs: AttrBag) -> AttrBag {
    popover_motion(attrs)
}

pub(crate) fn month_names(ctx: &ClosureCtx<'_>) -> Vec<String> {
    MONTHS.iter().map(|key| ctx.sdui(key)).collect()
}

pub(crate) fn initial_month(range: &DateRange) -> CivilMonth {
    range
        .start
        .as_deref()
        .or(range.end.as_deref())
        .and_then(CivilDate::parse)
        .map(CivilMonth::of)
        .unwrap_or_else(|| CivilMonth::of(civil::today()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_calendar_core(
    ctx: &ClosureCtx<'_>,
    month: CivilMonth,
    range: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    let months = month_names(ctx);
    let weekdays: Vec<String> = WEEKDAYS.iter().map(|key| ctx.sdui(key)).collect();
    let title = format!("{} {}", months[(month.month - 1) as usize], month.year);
    let prev_label = ctx.sdui("sdui-calendar-previous-month");
    let next_label = ctx.sdui("sdui-calendar-next-month");
    let columns: Vec<(u32, &str)> = (0..7)
        .map(|column| {
            let index = ((1 + column) % 7) as usize;
            (column, weekdays[index].as_str())
        })
        .collect();

    let slots = month.grid(1);
    let selected = [range.start.as_deref(), range.end.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(CivilDate::parse)
        .find(|date| CivilMonth::of(*date) == month);
    let stop = tab_stop(
        (1..=month.length())
            .filter_map(|day| month.day(day))
            .map(|date| (date, !interactive || out_of_bounds(&date.iso(), min, max))),
        selected,
        Some(civil::today()),
    );

    let pick_end = ctx.sdui("sdui-range-pick-end");
    sink.render(view! {
        <div class={ElementKind::CALENDAR_HEADER.default_classes()}>
            {Lazy::new(|s| render_nav_button(-1, &prev_label, interactive, s))}
            <span
                class={ElementKind::CALENDAR_TITLE.default_classes()}
                data-kxed-range-title=""
                aria-live="polite"
            >
                {&title}
            </span>
            {Lazy::new(|s| render_nav_button(1, &next_label, interactive, s))}
        </div>
        <table role="grid" aria-multiselectable="true" class={ElementKind::CALENDAR_GRID.default_classes()} aria-label={&title}>
            <thead>
                <tr>
                    @for (col, weekday) in &columns key=*col {
                        <th scope="col" class={ElementKind::CALENDAR_WEEKDAY.default_classes()}>{*weekday}</th>
                    }
                </tr>
            </thead>
            <tbody data-kxed-range-body="">
                {Lazy::new(|s| {
                    for week in slots.chunks(7) {
                        s.render(view! {
                            <tr>
                                {Lazy::new(|s| {
                                    for slot in week {
                                        match slot {
                                            Some(date) => render_cell(month, *date, range, min, max, interactive, stop, s),
                                            None => render_blank(s),
                                        }
                                    }
                                })}
                            </tr>
                        });
                    }
                })}
            </tbody>
        </table>
        <p class="kxed-sr-only" role="status" data-kxed-range-status={&pick_end}></p>
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_panel(
    ctx: &ClosureCtx<'_>,
    dialog: &AttrBag,
    month: CivilMonth,
    range: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    presets: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut panel_attrs = popover_motion(dialog.clone())
        .class(RANGE_CALENDAR.default_classes())
        .data("kxed-calendar-view", "day")
        .attr("x-show", "open")
        .attr("x-cloak", "");
    if let Some(zone) = civil::today_zone() {
        panel_attrs = panel_attrs.data("kxed-today-zone", zone);
    }
    sink.render(view! {
        <div ..panel_attrs>
            {Lazy::new(|s| presets(s))}
            <div class="kxed-range-calendar-main">
                {Lazy::new(|s| render_calendar_core(ctx, month, range, min, max, interactive, s))}
            </div>
        </div>
    });
}

fn render_nav_button(delta: i32, label: &str, interactive: bool, sink: &mut RenderSink<'_>) {
    let delta_str = delta.to_string();
    sink.render(view! {
        <button
            type="button"
            class={ElementKind::CALENDAR_NAV.default_classes()}
            aria-label={label}
            data-kxed-range-nav={&delta_str}
            disabled={!interactive}
        >
            {icons::step(delta < 0)}
        </button>
    });
}

fn out_of_bounds(iso: &str, min: Option<&str>, max: Option<&str>) -> bool {
    min.is_some_and(|lo| iso < lo) || max.is_some_and(|hi| iso > hi)
}

#[allow(clippy::too_many_arguments)]
fn render_cell(
    month: CivilMonth,
    date: CivilDate,
    range: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    stop: Option<CivilDate>,
    sink: &mut RenderSink<'_>,
) {
    let iso = date.iso();
    let is_start = range.start.as_deref() == Some(iso.as_str());
    let is_end = range.end.as_deref() == Some(iso.as_str());
    let selected = is_start || is_end;
    let in_range = match (&range.start, &range.end) {
        (Some(start), Some(end)) => iso.as_str() > start.as_str() && iso.as_str() < end.as_str(),
        _ => false,
    };
    let blocked = out_of_bounds(&iso, min, max);

    let mut button = tabindex(AttrBag::new(), stop == Some(date))
        .attr("type", "button")
        .class(ElementKind::CALENDAR_DAY.default_classes())
        .data("kxed-range-date", &iso)
        .data("kxed-day", &iso);
    if is_start && is_end {
        button = button.data("kxed-range-edge", "both");
    } else if is_start {
        button = button.data("kxed-range-edge", "start");
    } else if is_end {
        button = button.data("kxed-range-edge", "end");
    }
    if in_range {
        button = button.data("kxed-in-range", "true");
    }
    if date == civil::today() {
        button = button.data("today", "true").aria("current", "date");
    }
    if date.is_weekend() {
        button = button.data("weekend", "true");
    }
    if CivilMonth::of(date) != month {
        button = button.data("kxed-outside", "true");
    }
    if !interactive || blocked {
        button = button.boolean("disabled", true);
    }
    let day_text = date.day.to_string();
    sink.render(view! {
        <td class={ElementKind::CALENDAR_CELL.default_classes()} aria-selected={if selected { "true" } else { "false" }}>
            <button ..button>{&day_text}</button>
        </td>
    });
}

fn render_blank(sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <td class={ElementKind::CALENDAR_CELL.default_classes()}></td>
    });
}

/// 区间的一端。可见部分是触发按钮里的一段文字；值与单端禁用态放在不可见的状态框里，由 `dateRangePlugin` 读写。
pub(crate) struct Part<'a> {
    pub(crate) role: &'static str,
    pub(crate) value: &'a str,
    pub(crate) placeholder: &'a str,
    pub(crate) disabled: bool,
    pub(crate) readonly: bool,
}

impl Part<'_> {
    /// `extra` 是这一端的 wire 属性：字段把整值放在载体上，这里只挂乐观写值的标记；筛选器两端各自绑定一个 store key。
    pub(crate) fn render_state(&self, extra: AttrBag, sink: &mut RenderSink<'_>) {
        let input = extra
            .attr("type", "text")
            .attr("value", self.value)
            .boolean("hidden", true)
            .boolean("disabled", self.disabled)
            .boolean("readonly", self.readonly)
            .data("kxed-range-part", self.role);
        sink.render(view! { <input ..input> });
    }

    fn render_text(&self, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new()
            .data("kxed-range-text", self.role)
            .data("kxed-placeholder", self.placeholder);
        if self.value.is_empty() {
            attrs = attrs.class(DATE_INPUT_PLACEHOLDER.default_classes());
        }
        let text = if self.value.is_empty() {
            self.placeholder
        } else {
            self.value
        };
        sink.render(view! { <span ..attrs>{text}</span> });
    }
}

/// 触发按钮里的区间文字：日期按值原样显示，空的一端显示它的占位。
pub(crate) fn render_range_text(
    id: &str,
    start: &Part<'_>,
    separator: &str,
    end: &Part<'_>,
    sink: &mut RenderSink<'_>,
) {
    sink.render(view! {
        <span id={id} class={format!("{} kxed-date-range", DATE_INPUT_TEXT.default_classes())}>
            {Lazy::new(|s| start.render_text(s))}
            <span class="kxed-date-range-separator">{separator}</span>
            {Lazy::new(|s| end.render_text(s))}
        </span>
    });
}
