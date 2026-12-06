//! 服务端渲染的月历面板：日、月、年三级面板，展示位置与视图都在 `{name}:month` 一条路径上。
//! 日面板翻月是 `$field.prev` / `$field.next`，切换面板与月、年面板翻页是写整值的 `$field.select`。

mod days;
pub(in crate::sdui::fields::native) mod icons;
mod options;
mod periods;

pub(super) use options::CalendarOptions;

use super::civil::{self, CivilDate, CivilMonth};
use super::level::{parse_bound, CalendarLevel, PanelView};
use super::temporal::{Temporal, TemporalKind};
use super::time_panel;
use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::{
    nested::register_rendered, Closure, ClosureCtx, ElementKind, PreparedField, SchemaComponent,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml, Tooltip};
use options::{labels, MONTHS, WEEKDAYS};
use serde_json::{json, Value};

const CALENDAR_TITLE_TOOLTIP: ElementKind = ElementKind::new("kxed-calendar-title-tooltip");

struct Calendar {
    name: String,
    target: String,
    level: CalendarLevel,
    view: PanelView,
    selected: Option<CivilDate>,
    default_date: CivilDate,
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
    temporal: &Temporal,
    kind: TemporalKind,
    display: &str,
    active_tz: Option<&str>,
) -> Html {
    let calendar = Calendar::resolve(prepared, ctx, temporal, kind, display);
    let options = &temporal.calendar;
    let interactive = prepared.field().is_interactive(ctx);
    let step_raw = temporal
        .step
        .as_ref()
        .map(|step| step.get(ctx))
        .filter(|value| !value.is_empty());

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
    if !interactive {
        trigger = trigger.disabled();
    }
    wrap = wrap.child(trigger);

    let mut root = HtmlDiv::new()
        .class(ElementKind::DATE_PICKER.default_classes())
        .data("livecell-key", format!("date-picker:{}", calendar.name))
        .data("livecell-date-picker", "")
        .attr("x-data", "kxedPicker()")
        .attr("x-on:click.outside", "open = false")
        .attr("x-on:keydown.escape", "escape($event)");
    if let Some(tz) = active_tz {
        root = root.data("livecell-tz", tz);
    }
    if kind == TemporalKind::DateTime {
        let spec = time_panel::TimeStep::parse(step_raw.as_deref());
        root = root
            .data("livecell-time-picker", "")
            .data("kxed-time-mode", "datetime")
            .data("kxed-default-date", calendar.default_date.iso());
        if let Some(step) = &step_raw {
            root = root.data("kxed-time-step", step);
        }
        if spec.seconds {
            root = root.data("kxed-time-seconds", "true");
        }
    }
    root.child(wrap)
        .child(calendar.panel(ctx, temporal, kind, display, interactive, &panel_id))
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
        let default_date = selected
            .or_else(|| focused.as_deref().and_then(|date| parse_bound(date, false)))
            .unwrap_or_else(civil::today_utc);
        let anchor = CivilMonth::of(default_date);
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
            default_date,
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

    fn panel(
        &self,
        ctx: &ClosureCtx<'_>,
        temporal: &Temporal,
        kind: TemporalKind,
        display: &str,
        interactive: bool,
        panel_id: &str,
    ) -> Html {
        let options = &temporal.calendar;
        let step = temporal
            .step
            .as_ref()
            .map(|item| item.get(ctx))
            .filter(|value| !value.is_empty());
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
        let mut panel = slide_motion(HtmlDiv::new())
            .id(panel_id)
            .class(ElementKind::CALENDAR.default_classes())
            .data("kxed-calendar-view", view)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        if let Some(items) = temporal.datalist.as_ref().map(|list| list.get(ctx)) {
            if let Some(chips) = time_panel::presets(&items, display, None, None, interactive) {
                panel = panel.child(chips);
            }
        }
        panel = panel.child(header).child(grid);
        if kind == TemporalKind::DateTime {
            panel = panel.child(time_panel::datetime_section(
                display,
                step.as_deref(),
                interactive,
            ));
        }
        panel.to_html()
    }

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
            .data("kxed-date", value)
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", json!([self.target, value]).to_string())
            .data("livecell-label", value);
        if self.close_on_select {
            button = button.attr("x-on:click", "open = false");
        }
        button
    }

    fn switch_title(&self, ctx: &ClosureCtx<'_>, purpose: String, title: HtmlButton) -> Html {
        Tooltip::html(purpose, title.to_html())
            .key(format!("calendar-title-{}", self.target))
            .class(CALENDAR_TITLE_TOOLTIP.default_classes())
            .render_schema(ctx)
    }
}

fn header(previous: HtmlButton, title: Html, next: HtmlButton) -> HtmlDiv {
    HtmlDiv::new()
        .class(ElementKind::CALENDAR_HEADER.default_classes())
        .child(previous)
        .child(title)
        .child(next)
}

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

fn clock(display: &str) -> String {
    display
        .split_once('T')
        .map(|(_, time)| time)
        .filter(|time| time.len() >= 5 && time.as_bytes()[2] == b':')
        .unwrap_or("00:00")
        .to_string()
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}
