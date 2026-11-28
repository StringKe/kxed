//! 服务端渲染的月历面板：日、月、年三级面板，展示位置与视图都在 `{name}:month` 一条路径上。
//! 日面板翻月是 `$field.prev` / `$field.next`，切换面板与月、年面板翻页是写整值的 `$field.select`。
//! 面板结构在每次往返里重新算出，浏览器只负责显隐。

mod days;
mod icons;
mod periods;

use super::civil::{self, CivilDate, CivilMonth};
use super::level::{parse_bound, CalendarLevel, PanelView};
use super::temporal::{Temporal, TemporalKind};
use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::SchemaComponent;
use crate::sdui::schema::{
    nested::register_rendered, Closure, ClosureCtx, ElementKind, PreparedField,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml, Tooltip};
use serde_json::{json, Value};

/// 标题按钮外的 Tooltip 锚点，datetime.css 让它占住标题本身的弹性宽度。
const CALENDAR_TITLE_TOOLTIP: ElementKind = ElementKind::new("kxed-calendar-title-tooltip");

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

fn text(key: &'static str) -> Closure<String> {
    crate::sdui::i18n::msg(key)
}

fn names(keys: &'static [&'static str]) -> Closure<Vec<String>> {
    Closure::new(move |ctx| keys.iter().map(|key| ctx.sdui(key)).collect())
}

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
    pub(super) month_view_label: Closure<String>,
    pub(super) year_view_label: Closure<String>,
    pub(super) previous_year_label: Closure<String>,
    pub(super) next_year_label: Closure<String>,
    pub(super) previous_decade_label: Closure<String>,
    pub(super) next_decade_label: Closure<String>,
}

impl CalendarOptions {
    pub(super) fn new() -> Self {
        Self {
            first_day_of_week: Closure::value(1),
            disabled_dates: Closure::value(Vec::new()),
            close_on_date_selection: Closure::value(false),
            default_focused_date: None,
            month_labels: names(&MONTHS),
            weekday_labels: names(&WEEKDAYS),
            open_label: text("sdui-calendar-open"),
            previous_label: text("sdui-calendar-previous-month"),
            next_label: text("sdui-calendar-next-month"),
            month_view_label: text("sdui-calendar-choose-month"),
            year_view_label: text("sdui-calendar-choose-year"),
            previous_year_label: text("sdui-calendar-previous-year"),
            next_year_label: text("sdui-calendar-next-year"),
            previous_decade_label: text("sdui-calendar-previous-decade"),
            next_decade_label: text("sdui-calendar-next-decade"),
        }
    }
}

/// 一次渲染里解析好的月历状态，避免把十来个参数串在函数签名上。
struct Calendar {
    name: String,
    /// `ClosureCtx::item_path` 换算后的字段名，只进 `$field.*` 参数。
    target: String,
    level: CalendarLevel,
    view: PanelView,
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
    let mut trigger = HtmlButton::new()
        .r#type("button")
        .class(ElementKind::DATE_TRIGGER.default_classes())
        .attr("x-on:click", "open = !open")
        .attr("x-bind:aria-expanded", "open")
        .aria("controls", &panel_id)
        .aria("label", options.open_label.get(ctx))
        .child(icons::open());
    if !prepared.field().is_interactive(ctx) {
        trigger = trigger.disabled();
    }
    wrap = wrap.child(trigger);
    HtmlDiv::new()
        .class(ElementKind::DATE_PICKER.default_classes())
        .data("livecell-key", format!("date-picker:{}", calendar.name))
        .attr("x-data", "kxedPicker()")
        .attr("x-on:click.outside", "open = false")
        .attr("x-on:keydown.escape", "escape($event)")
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
        let level = temporal.level;
        let selected = level.parse(display);
        let focused = options
            .default_focused_date
            .as_ref()
            .map(|date| date.get(ctx));
        let path = format!("{}:month", prepared.name);
        let read = ctx.get(&path);
        let anchor = selected
            .or_else(|| focused.as_deref().and_then(|date| parse_bound(date, false)))
            .map(CivilMonth::of)
            .unwrap_or_else(|| CivilMonth::of(civil::today_utc()));
        let view = read
            .and_then(PanelView::read)
            .map_or_else(|| PanelView::home(level, anchor), |view| view.clamp(level));
        if let PanelView::Days(month) = view {
            register_rendered(
                ctx,
                &path,
                RenderedCollection::Cursor {
                    shown: month.ordinal(),
                    read: read.cloned(),
                },
            );
        }
        Self {
            name: prepared.name.clone(),
            target: ctx.item_path(&prepared.name),
            level,
            view,
            selected,
            min: bound(&temporal.min, ctx, false),
            max: bound(&temporal.max, ctx, true),
            disabled: options.disabled_dates.get(ctx),
            first_column: u32::from(options.first_day_of_week.get(ctx).clamp(1, 7)) % 7,
            months: labels(options.month_labels.get(ctx), &MONTHS, ctx),
            weekdays: labels(options.weekday_labels.get(ctx), &WEEKDAYS, ctx),
            time: (kind == TemporalKind::DateTime).then(|| clock(display)),
            close_on_select: options.close_on_date_selection.get(ctx),
        }
    }

    fn panel(&self, ctx: &ClosureCtx<'_>, options: &CalendarOptions, panel_id: &str) -> Html {
        let (view, header, grid) = match self.view {
            PanelView::Days(month) => (
                "day",
                self.days_header(ctx, options, month),
                self.days_grid(month),
            ),
            PanelView::Months(year) => (
                "month",
                self.months_header(ctx, options, year),
                self.months_grid(year),
            ),
            PanelView::Years(year) => (
                "year",
                self.years_header(ctx, options, year),
                self.years_grid(year),
            ),
        };
        slide_motion(HtmlDiv::new())
            .id(panel_id)
            .class(ElementKind::CALENDAR.default_classes())
            .data("kxed-calendar-view", view)
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .child(header)
            .child(grid)
            .to_html()
    }

    /// 写面板状态的按钮：参数是整值，同一次渲染上重复点击落在同一个位置。
    fn view_button(&self, kind: ElementKind, value: Value, content: &str) -> HtmlButton {
        let params = json!([format!("{}:month", self.target), value]);
        HtmlButton::new()
            .r#type("button")
            .class(kind.default_classes())
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", params.to_string())
            .data("livecell-optimistic", "false")
            .child(Html::text(content))
    }

    /// 翻页按钮只画箭头，往回翻与往后翻的名字由 `aria-label` 给出；点击写的是整值，与标题按钮同一条路径。
    fn step_button(&self, backward: bool, value: Value) -> HtmlButton {
        let params = json!([format!("{}:month", self.target), value]);
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::CALENDAR_NAV.default_classes())
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", params.to_string())
            .data("livecell-optimistic", "false")
            .child(icons::step(backward))
    }

    /// 字段粒度上的最终取值按钮。越界的格渲染成 disabled，不带任何 wire 属性。
    fn pick_button(
        &self,
        kind: ElementKind,
        content: &str,
        value: &str,
        selected: bool,
        blocked: bool,
    ) -> HtmlButton {
        let mut button = HtmlButton::new()
            .r#type("button")
            .class(kind.default_classes())
            .aria("selected", if selected { "true" } else { "false" })
            .child(Html::text(content));
        if blocked {
            return button.disabled();
        }
        button = button
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", json!([self.target, value]).to_string())
            .data("livecell-label", value);
        if self.close_on_select {
            button = button.attr("x-on:click", "open = false");
        }
        button
    }
}

fn header(previous: HtmlButton, title: Html, next: HtmlButton) -> HtmlDiv {
    HtmlDiv::new()
        .class(ElementKind::CALENDAR_HEADER.default_classes())
        .child(previous)
        .child(title)
        .child(next)
}

impl Calendar {
    /// 可点的面板标题：可见文字是当前月份或年份，切换用途由 SDUI Tooltip 在悬停与聚焦时给出。
    /// 同页几个月历的说明文字相同，按字段取 key，说明 id 才不重复。
    fn switch_title(&self, ctx: &ClosureCtx<'_>, purpose: String, title: HtmlButton) -> Html {
        Tooltip::html(purpose, title.to_html())
            .key(format!("calendar-title-{}", self.target))
            .class(CALENDAR_TITLE_TOOLTIP.default_classes())
            .render_schema(ctx)
    }
}

/// 不可点的面板标题，年面板的十年区间用它。
fn static_title(content: &str) -> Html {
    HtmlSpan::new()
        .class(ElementKind::CALENDAR_TITLE.default_classes())
        .aria("live", "polite")
        .child(Html::text(content))
        .to_html()
}

fn bound(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>, upper: bool) -> Option<CivilDate> {
    parse_bound(&value.as_ref()?.get(ctx), upper)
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

/// 文案数组长度不足时退回按 page 语言取的内置标签，越界索引会直接 panic 掉整页渲染。
fn labels(authored: Vec<String>, fallback: &[&str], ctx: &ClosureCtx<'_>) -> Vec<String> {
    if authored.len() == fallback.len() {
        authored
    } else {
        fallback.iter().map(|key| ctx.sdui(key)).collect()
    }
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}
