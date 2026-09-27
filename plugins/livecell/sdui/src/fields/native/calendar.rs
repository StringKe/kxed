//! 服务端渲染的月历面板。翻月是 `$field.prev` / `$field.next`，从展示的月份起算；
//! 日期字段选日是 `$field.select`，日期时间字段是只换日期的 `$field.date`。面板结构在每次往返里重新算出，浏览器只负责显隐。

use super::civil::{self, CivilDate, CivilMonth};
use super::temporal::{Temporal, TemporalKind};
use crate::schema::{nested::register_rendered, Closure, ClosureCtx, ElementKind, PreparedField};
use crate::store::rendered::RenderedCollection;
use crate::{
    Html, HtmlButton, HtmlDiv, HtmlSpan, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr,
    ToHtml,
};
use serde_json::{json, Value};

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// 月历模式的声明面。全部是 `Closure`，因此可见性与文案都能随记录变化。
pub(super) struct CalendarOptions {
    pub(super) first_day_of_week: Closure<u8>,
    pub(super) disabled_dates: Closure<Vec<String>>,
    pub(super) close_on_date_selection: Closure<bool>,
    pub(super) default_focused_date: Option<Closure<String>>,
    pub(super) month_labels: Closure<Vec<String>>,
    pub(super) weekday_labels: Closure<Vec<String>>,
    pub(super) open_label: Closure<String>,
    pub(super) previous_label: Closure<String>,
    pub(super) next_label: Closure<String>,
}

impl CalendarOptions {
    pub(super) fn new() -> Self {
        Self {
            first_day_of_week: Closure::value(1),
            disabled_dates: Closure::value(Vec::new()),
            close_on_date_selection: Closure::value(false),
            default_focused_date: None,
            month_labels: Closure::value(MONTHS.iter().map(|name| name.to_string()).collect()),
            weekday_labels: Closure::value(WEEKDAYS.iter().map(|name| name.to_string()).collect()),
            open_label: Closure::value("Calendar".to_string()),
            previous_label: Closure::value("Previous month".to_string()),
            next_label: Closure::value("Next month".to_string()),
        }
    }
}

/// 一次渲染里解析好的月历状态，避免把十来个参数串在函数签名上。
struct Calendar {
    name: String,
    /// `ClosureCtx::item_path` 换算后的字段名，只进 `$field.*` 参数。
    target: String,
    month: CivilMonth,
    selected: Option<CivilDate>,
    min: Option<CivilDate>,
    max: Option<CivilDate>,
    disabled: Vec<String>,
    first_column: u32,
    months: Vec<String>,
    weekdays: Vec<String>,
    time: Option<String>,
    close_on_select: bool,
}

pub(super) fn picker(
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    input: Html,
    datalist: Html,
    temporal: &Temporal,
    kind: TemporalKind,
    display: &str,
) -> Html {
    let calendar = Calendar::resolve(prepared, ctx, temporal, kind, display);
    let options = &temporal.calendar;
    let mut wrap = HtmlDiv::new().class(ElementKind::INPUT_WRAP.default_classes());
    if let Some(prefix) = &prepared.field().prefix {
        wrap = wrap.child(affix(prefix.get(ctx)));
    }
    wrap = wrap.child(input);
    if let Some(suffix) = &prepared.field().suffix {
        wrap = wrap.child(affix(suffix.get(ctx)));
    }
    let panel_id = format!("{}-calendar", calendar.name);
    wrap = wrap.child(
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::DATE_TRIGGER.default_classes())
            .attr("x-on:click", "open = !open")
            .attr("x-bind:aria-expanded", "open")
            .aria("controls", &panel_id)
            .child(Html::text(&options.open_label.get(ctx))),
    );
    HtmlDiv::new()
        .class(ElementKind::DATE_PICKER.default_classes())
        .data("livecell-key", format!("date-picker:{}", calendar.name))
        .attr("x-data", "{open:false}")
        .child(wrap)
        .child(datalist)
        .child(calendar.panel(ctx, options, &panel_id))
        .to_html()
}

impl Calendar {
    fn resolve(
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        temporal: &Temporal,
        kind: TemporalKind,
        display: &str,
    ) -> Self {
        let options = &temporal.calendar;
        let selected = CivilDate::parse(display);
        let focused = options
            .default_focused_date
            .as_ref()
            .map(|date| date.get(ctx));
        let path = format!("{}:month", prepared.name);
        let read = ctx.get(&path);
        let month = read
            .and_then(|value| match value {
                Value::Number(number) => number.as_i64().map(CivilMonth::from_ordinal),
                Value::String(text) => CivilMonth::parse(text),
                _ => None,
            })
            .or_else(|| selected.map(CivilMonth::of))
            .or_else(|| focused.as_deref().and_then(CivilMonth::parse))
            .unwrap_or_else(|| CivilMonth::of(civil::today_utc()));
        let shown = month.ordinal();
        register_rendered(
            ctx,
            &path,
            RenderedCollection::Cursor {
                shown,
                read: read.cloned(),
            },
        );
        let months = labels(options.month_labels.get(ctx), &MONTHS);
        let weekdays = labels(options.weekday_labels.get(ctx), &WEEKDAYS);
        Self {
            name: prepared.name.clone(),
            target: ctx.item_path(&prepared.name),
            month,
            selected,
            min: bound(&temporal.min, ctx),
            max: bound(&temporal.max, ctx),
            disabled: options.disabled_dates.get(ctx),
            first_column: u32::from(options.first_day_of_week.get(ctx).clamp(1, 7)) % 7,
            months,
            weekdays,
            time: (kind == TemporalKind::DateTime).then(|| clock(display)),
            close_on_select: options.close_on_date_selection.get(ctx),
        }
    }

    fn title(&self, month: CivilMonth) -> String {
        format!("{} {}", self.months[(month.month - 1) as usize], month.year)
    }

    fn panel(&self, ctx: &ClosureCtx<'_>, options: &CalendarOptions, panel_id: &str) -> Html {
        let title = self.title(self.month);
        HtmlDiv::new()
            .id(panel_id)
            .class(ElementKind::CALENDAR.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .child(self.header(ctx, options, &title))
            .child(self.grid(&title))
            .to_html()
    }

    fn header(&self, ctx: &ClosureCtx<'_>, options: &CalendarOptions, title: &str) -> HtmlDiv {
        HtmlDiv::new()
            .class(ElementKind::CALENDAR_HEADER.default_classes())
            .child(self.nav(-1, &options.previous_label.get(ctx)))
            .child(
                HtmlSpan::new()
                    .class(ElementKind::CALENDAR_TITLE.default_classes())
                    .aria("live", "polite")
                    .child(Html::text(title)),
            )
            .child(self.nav(1, &options.next_label.get(ctx)))
    }

    /// 翻月按钮的可见文案就是目标月份，因此不需要任何箭头字形。参数只带方向：
    /// 目标月份由服务端从展示的月份起算，同一次渲染上先后点上一月与下一月会回到原月。
    fn nav(&self, delta: i32, label: &str) -> HtmlButton {
        let target = self.month.shift(delta);
        let action = if delta < 0 {
            crate::FIELD_PREV
        } else {
            crate::FIELD_NEXT
        };
        let params = serde_json::to_string(&[format!("{}:month", self.target)])
            .expect("calendar params serialize");
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::CALENDAR_NAV.default_classes())
            .aria("label", label)
            .data("livecell-click", action)
            .data("livecell-params", params)
            .child(Html::text(&self.title(target)))
    }

    fn grid(&self, title: &str) -> HtmlTable {
        let head = HtmlThead::new().child(HtmlTr::new().children((0..7).map(|column| {
            let index = ((self.first_column + column) % 7) as usize;
            HtmlTh::new()
                .scope("col")
                .class(ElementKind::CALENDAR_WEEKDAY.default_classes())
                .child(Html::text(&self.weekdays[index]))
                .to_html()
        })));
        HtmlTable::new()
            .class(ElementKind::CALENDAR_GRID.default_classes())
            .aria("label", title)
            .child(head)
            .child(HtmlTbody::new().children(self.weeks()))
    }

    fn weeks(&self) -> Vec<Html> {
        let first = self.month.day(1).map(CivilDate::weekday).unwrap_or(0);
        let lead = (first + 7 - self.first_column) % 7;
        let length = self.month.length();
        let mut cells: Vec<Html> = (0..lead).map(|_| self.blank()).collect();
        cells.extend((1..=length).map(|day| self.cell(day)));
        while !cells.len().is_multiple_of(7) {
            cells.push(self.blank());
        }
        cells
            .chunks(7)
            .map(|week| HtmlTr::new().children(week.to_vec()).to_html())
            .collect()
    }

    fn blank(&self) -> Html {
        HtmlTd::new()
            .class(ElementKind::CALENDAR_CELL.default_classes())
            .to_html()
    }

    fn cell(&self, day: u32) -> Html {
        let Some(date) = self.month.day(day) else {
            return self.blank();
        };
        let iso = date.iso();
        let selected = self.selected == Some(date);
        let blocked = self.min.is_some_and(|min| date < min)
            || self.max.is_some_and(|max| date > max)
            || self.disabled.iter().any(|entry| entry == &iso);
        // 日期时间字段选日只发日期：时刻由服务端取应用那一刻的值，展示的时刻只在当前值没有时刻时兜底。
        let (action, params) = match &self.time {
            Some(time) => (crate::FIELD_DATE, json!([self.target, iso, time])),
            None => (crate::FIELD_SELECT, json!([self.target, iso])),
        };
        let mut button = HtmlButton::new()
            .r#type("button")
            .class(ElementKind::CALENDAR_DAY.default_classes())
            .aria("selected", if selected { "true" } else { "false" })
            .child(Html::text(&day.to_string()));
        if blocked {
            button = button.disabled();
        } else {
            button = button
                .data("livecell-click", action)
                .data("livecell-params", params.to_string());
            if self.close_on_select {
                button = button.attr("x-on:click", "open = false");
            }
        }
        HtmlTd::new()
            .class(ElementKind::CALENDAR_CELL.default_classes())
            .child(button)
            .to_html()
    }
}

fn bound(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<CivilDate> {
    CivilDate::parse(&value.as_ref()?.get(ctx))
}

/// 页面展示的时刻，缺失或不成形时是 00:00；只作 `$field.date` 在当前值没有时刻时的兜底。
fn clock(display: &str) -> String {
    display
        .split_once('T')
        .map(|(_, time)| time)
        .filter(|time| time.len() >= 5 && time.as_bytes()[2] == b':')
        .unwrap_or("00:00")
        .to_string()
}

/// 文案数组长度不足时退回内置英文标签，越界索引会直接 panic 掉整页渲染。
fn labels(authored: Vec<String>, fallback: &[&str]) -> Vec<String> {
    if authored.len() == fallback.len() {
        authored
    } else {
        fallback.iter().map(|name| name.to_string()).collect()
    }
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}
