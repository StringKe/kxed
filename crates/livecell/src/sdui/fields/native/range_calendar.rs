//! RangePicker 的自定义区间月历浮层：首屏由服务端渲染当月网格，浏览器 `dateRangePlugin` 支持纯前端翻月与两次点选区间高亮。

use super::calendar::icons;
use super::civil::{self, CivilDate, CivilMonth};
use super::range_value::DateRange;
use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{
    Html, HtmlAttributes, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, HtmlTable, HtmlTbody, HtmlTd,
    HtmlTh, HtmlThead, HtmlTr, ToHtml,
};

const ISO_DATE_PATTERN: &str = r"\d{4}-\d{2}-\d{2}";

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

pub(super) fn month_names(ctx: &ClosureCtx<'_>) -> Vec<String> {
    MONTHS.iter().map(|key| ctx.sdui(key)).collect()
}

pub(super) fn initial_month(range: &DateRange) -> CivilMonth {
    range
        .start
        .as_deref()
        .or(range.end.as_deref())
        .and_then(CivilDate::parse)
        .map(CivilMonth::of)
        .unwrap_or_else(|| CivilMonth::of(civil::today_utc()))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn panel(
    ctx: &ClosureCtx<'_>,
    panel_id: &str,
    month: CivilMonth,
    range: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    presets: Option<Html>,
) -> Html {
    let months = month_names(ctx);
    let weekdays: Vec<String> = WEEKDAYS.iter().map(|key| ctx.sdui(key)).collect();
    let title = format!("{} {}", months[(month.month - 1) as usize], month.year);

    let prev = nav_button(-1, &ctx.sdui("sdui-calendar-previous-month"), interactive);
    let next = nav_button(1, &ctx.sdui("sdui-calendar-next-month"), interactive);
    let header = HtmlDiv::new()
        .class(ElementKind::CALENDAR_HEADER.default_classes())
        .child(prev)
        .child(
            HtmlSpan::new()
                .class(ElementKind::CALENDAR_TITLE.default_classes())
                .data("kxed-range-title", "")
                .aria("live", "polite")
                .child(Html::text(&title)),
        )
        .child(next);

    let head = HtmlThead::new().child(HtmlTr::new().children((0..7).map(|column| {
        let index = ((1 + column) % 7) as usize;
        HtmlTh::new()
            .scope("col")
            .class(ElementKind::CALENDAR_WEEKDAY.default_classes())
            .child(Html::text(&weekdays[index]))
            .to_html()
    })));

    let first = month.day(1).map(CivilDate::weekday).unwrap_or(0);
    let lead = (first + 7 - 1) % 7;
    let mut cells: Vec<Html> = (0..lead).map(|_| blank()).collect();
    cells.extend((1..=month.length()).map(|day| cell(month, day, range, min, max, interactive)));
    while !cells.len().is_multiple_of(7) {
        cells.push(blank());
    }
    let rows = cells
        .chunks(7)
        .map(|week| HtmlTr::new().children(week.to_vec()).to_html());

    let grid = HtmlTable::new()
        .class(ElementKind::CALENDAR_GRID.default_classes())
        .aria("label", &title)
        .child(head)
        .child(HtmlTbody::new().data("kxed-range-body", "").children(rows));

    let mut panel = slide_motion(HtmlDiv::new())
        .id(panel_id)
        .class(RANGE_CALENDAR.default_classes())
        .data("kxed-calendar-view", "day")
        .attr("x-show", "open")
        .attr("x-cloak", "");
    if let Some(presets) = presets {
        panel = panel.child(presets);
    }
    panel.child(header).child(grid).to_html()
}

fn nav_button(delta: i32, label: &str, interactive: bool) -> HtmlButton {
    let mut button = HtmlButton::new()
        .r#type("button")
        .class(ElementKind::CALENDAR_NAV.default_classes())
        .aria("label", label)
        .data("kxed-range-nav", delta.to_string())
        .child(icons::step(delta < 0));
    if !interactive {
        button = button.disabled();
    }
    button
}

fn cell(
    month: CivilMonth,
    day: u32,
    range: &DateRange,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
) -> Html {
    let Some(date) = month.day(day) else {
        return blank();
    };
    let iso = date.iso();
    let is_start = range.start.as_deref() == Some(iso.as_str());
    let is_end = range.end.as_deref() == Some(iso.as_str());
    let selected = is_start || is_end;
    let in_range = match (&range.start, &range.end) {
        (Some(start), Some(end)) => iso.as_str() > start.as_str() && iso.as_str() < end.as_str(),
        _ => false,
    };
    let blocked =
        min.is_some_and(|lo| iso.as_str() < lo) || max.is_some_and(|hi| iso.as_str() > hi);

    let mut button = HtmlButton::new()
        .r#type("button")
        .class(ElementKind::CALENDAR_DAY.default_classes())
        .data("kxed-range-date", &iso)
        .aria("selected", if selected { "true" } else { "false" })
        .child(Html::text(&day.to_string()));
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
    if !interactive || blocked {
        button = button.disabled();
    }
    HtmlTd::new()
        .class(ElementKind::CALENDAR_CELL.default_classes())
        .child(button)
        .to_html()
}

fn blank() -> Html {
    HtmlTd::new()
        .class(ElementKind::CALENDAR_CELL.default_classes())
        .to_html()
}

/// 一端文本输入框。只带编辑面属性，`name` 与 wire 契约都在载体上，表单提交因此只出现一次整值。
pub(super) struct Part {
    pub(super) id: String,
    pub(super) role: &'static str,
    pub(super) value: Option<String>,
    pub(super) label: String,
    pub(super) placeholder: String,
    pub(super) disabled: bool,
    pub(super) opens_panel: bool,
}

impl Part {
    pub(super) fn render(self, attributes: HtmlAttributes) -> Html {
        let mut input = HtmlInput::new()
            .with_attributes(attributes)
            .id(self.id)
            .r#type("text")
            .autocomplete("off")
            .pattern(ISO_DATE_PATTERN)
            .value(self.value.unwrap_or_default())
            .placeholder(self.placeholder)
            .aria("label", self.label)
            .data("kxed-range-part", self.role);
        if self.opens_panel {
            input = input
                .attr("x-on:focus", "open = true")
                .attr("x-on:click", "open = true");
        }
        if self.disabled {
            input = input.disabled();
        }
        input.to_html()
    }
}
