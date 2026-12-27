//! 服务端渲染的月历面板：日、月、年三级面板，展示位置与视图都在 `{name}:month` 一条路径上。
//! 日面板翻月是 `$field.prev` / `$field.next`，切换面板与月、年面板翻页是写整值的 `$field.select`。

mod days;
pub(in crate::sdui::fields::native) mod icons;
mod options;
mod periods;

pub(super) use options::CalendarOptions;

use super::civil::{self, CivilDate, CivilMonth};
use super::level::{CalendarLevel, PanelView, parse_bound};
use super::temporal::{Temporal, TemporalKind};
use super::time_panel;
use crate::sdui::fields::autocomplete::listbox::popover_motion;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, PreparedField, SchemaComponent, nested::register_rendered,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, Tooltip, view};
use options::{MONTHS, SHORT_MONTHS, WEEKDAYS, labels};
use serde_json::{Value, json};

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
    short_months: Vec<String>,
    weekdays: Vec<String>,
    time: Option<String>,
    close_on_select: bool,
    live: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_picker(
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    input: impl Fn(&mut RenderSink<'_>),
    temporal: &Temporal,
    kind: TemporalKind,
    display: &str,
    active_tz: Option<&str>,
    panel_id: &str,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_form_widgets(sink);
    let calendar = Calendar::resolve(prepared, ctx, temporal, kind, display);
    if prepared.field().visible.get(ctx) && prepared.field().is_interactive(ctx) {
        ctx.offer_local_choice(
            prepared.field(),
            &prepared.name,
            &prepared.control_attributes(),
        );
    }
    let interactive = prepared.field().is_interactive(ctx);
    let step_raw = temporal
        .step
        .as_ref()
        .map(|step| step.get(ctx))
        .filter(|value| !value.is_empty());

    let mut root = AttrBag::new()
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
    let prefix = prepared.field().prefix.as_ref().map(|p| p.get(ctx));
    let suffix = prepared.field().suffix.as_ref().map(|s| s.get(ctx));
    sink.render(view! {
        <div ..root>
            <div class={ElementKind::INPUT_WRAP.default_classes()}>
                {prefix.as_deref().map(|p| view! {
                    <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(p)}</span>
                })}
                {Lazy::new(|s| input(s))}
                {suffix.as_deref().map(|s| view! {
                    <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(s)}</span>
                })}
            </div>
            {Lazy::new(|s| calendar.render_panel(ctx, temporal, kind, display, interactive, panel_id, s))}
        </div>
    });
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
            .unwrap_or_else(civil::today);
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
            months: labels(options.authored_months(ctx), &MONTHS, ctx),
            short_months: labels(options.authored_months(ctx), &SHORT_MONTHS, ctx),
            weekdays: labels(options.weekday_labels.get(ctx), &WEEKDAYS, ctx),
            time: (kind == TemporalKind::DateTime).then(|| clock(display)),
            close_on_select: options
                .close_on_date_selection
                .as_ref()
                .map_or(kind == TemporalKind::Date, |close| close.get(ctx)),
            live: prepared.field().live.is_some(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel(
        &self,
        ctx: &ClosureCtx<'_>,
        temporal: &Temporal,
        kind: TemporalKind,
        display: &str,
        interactive: bool,
        panel_id: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let options = &temporal.calendar;
        let step = temporal
            .step
            .as_ref()
            .map(|item| item.get(ctx))
            .filter(|value| !value.is_empty());
        let view = match self.view {
            PanelView::Days(_) => "day",
            PanelView::Months(_) => "month",
            PanelView::Years(_) => "year",
        };
        let mut panel_attrs = popover_motion(AttrBag::new())
            .id(panel_id)
            .class(ElementKind::CALENDAR.default_classes())
            .data("kxed-calendar-view", view)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        if let Some(zone) = civil::today_zone() {
            panel_attrs = panel_attrs.data("kxed-today-zone", zone);
        }
        let presets = temporal.datalist.as_ref().map(|list| list.get(ctx));
        let step_ref = step.as_deref();
        sink.render(view! {
            <div ..panel_attrs>
                {presets.as_deref().map(|items| Lazy::new(move |s| {
                    time_panel::render_presets(items, display, None, None, interactive, s);
                }))}
                {Lazy::new(|s| match self.view {
                    PanelView::Days(month) => {
                        self.render_days_header(ctx, options, month, s);
                        self.render_days_grid(month, s);
                    }
                    PanelView::Months(year) => {
                        self.render_months_header(ctx, options, year, s);
                        self.render_months_grid(year, s);
                    }
                    PanelView::Years(year) => {
                        self.render_years_header(ctx, options, year, s);
                        self.render_years_grid(year, s);
                    }
                })}
                @if kind == TemporalKind::DateTime {
                    {Lazy::new(|s| {
                        time_panel::render_datetime_section(display, step_ref, interactive, s);
                    })}
                }
            </div>
        });
    }

    fn view_button_attrs(&self, kind: ElementKind, value: Value) -> AttrBag {
        let params = json!([format!("{}:month", self.target), value]);
        AttrBag::new()
            .attr("type", "button")
            .class(kind.default_classes())
            .data("livecell-click", crate::sdui::FIELD_SELECT)
            .data("livecell-params", params.to_string())
            .data("livecell-optimistic", "false")
    }

    fn render_step_button(
        &self,
        backward: bool,
        value: Value,
        label: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let params = json!([format!("{}:month", self.target), value]).to_string();
        sink.render(view! {
            <button
                type="button"
                class={ElementKind::CALENDAR_NAV.default_classes()}
                data-livecell-click={crate::sdui::FIELD_SELECT}
                data-livecell-params={&params}
                data-livecell-optimistic="false"
                aria-label={label}
            >
                {icons::step(backward)}
            </button>
        });
    }

    fn pick_button_attrs(
        &self,
        kind: ElementKind,
        value: &str,
        selected: bool,
        blocked: bool,
        stop: bool,
    ) -> AttrBag {
        let mut button = super::picker_input::tabindex(AttrBag::new(), stop)
            .attr("type", "button")
            .class(kind.default_classes())
            .aria("selected", if selected { "true" } else { "false" });
        if blocked {
            return button.boolean("disabled", true);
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

    fn render_switch_title(
        &self,
        ctx: &ClosureCtx<'_>,
        purpose: &str,
        title_html: &str,
        sink: &mut RenderSink<'_>,
    ) {
        Tooltip::raw_html(purpose, title_html)
            .key(format!("calendar-title-{}", self.target))
            .class(CALENDAR_TITLE_TOOLTIP.default_classes())
            .render_schema(ctx, sink);
    }
}

fn render_header(
    sink: &mut RenderSink<'_>,
    previous: impl Fn(&mut RenderSink<'_>),
    title: impl Fn(&mut RenderSink<'_>),
    next: impl Fn(&mut RenderSink<'_>),
) {
    sink.render(view! {
        <div class={ElementKind::CALENDAR_HEADER.default_classes()}>
            {Lazy::new(|s| previous(s))}
            {Lazy::new(|s| title(s))}
            {Lazy::new(|s| next(s))}
        </div>
    });
}

fn render_static_title(content: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <span class={ElementKind::CALENDAR_TITLE.default_classes()} aria-live="polite">{content}</span>
    });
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
