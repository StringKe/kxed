//! 自定义时间选择面板：供 `TimePicker` 独立浮层与 `DateTimePicker` 月历底部时间区共用。
//! 彻底不渲染浏览器原生 `<input type="time">` 与 `<datalist>`，由 `custom-color-time.ts` 委托点击合成时间写回文本框。

mod columns;

pub(crate) use columns::render_presets;

use super::calendar::icons;
use super::temporal::Temporal;
use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::{ClosureCtx, ElementKind, PreparedField};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};
use columns::{render_columns, render_footer};

const TIME_PICKER: ElementKind = ElementKind::new("kxed-date-picker kxed-time-picker");
const TIME_TRIGGER: ElementKind = ElementKind::new("kxed-date-trigger kxed-time-trigger");
const TIME_PANEL: ElementKind = ElementKind::new("kxed-picker-popup kxed-time-panel");
const CALENDAR_TIME: ElementKind = ElementKind::new("kxed-calendar-time");

/// 由 `step` 推演出的时间列精度：步长小于 60 秒启用秒列，60 的整倍数按分钟步进。
#[derive(Clone, Copy)]
pub(super) struct TimeStep {
    pub(super) seconds: bool,
    pub(super) minute_step: u32,
    pub(super) second_step: u32,
}

impl TimeStep {
    pub(super) fn parse(step: Option<&str>) -> Self {
        let Some(raw) = step.and_then(|value| value.trim().parse::<u32>().ok()) else {
            return Self {
                seconds: false,
                minute_step: 1,
                second_step: 1,
            };
        };
        if raw == 0 {
            return Self {
                seconds: false,
                minute_step: 1,
                second_step: 1,
            };
        }
        if raw < 60 {
            return Self {
                seconds: true,
                minute_step: 1,
                second_step: raw,
            };
        }
        let minute_step = (raw / 60).clamp(1, 30);
        Self {
            seconds: false,
            minute_step,
            second_step: 1,
        }
    }
}

pub(super) fn render_picker(
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    input: impl Fn(&mut RenderSink<'_>),
    temporal: &Temporal,
    display: &str,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_form_widgets(sink);
    let interactive = prepared.field().is_interactive(ctx);
    let min = temporal
        .min
        .as_ref()
        .map(|v| v.get(ctx))
        .filter(|s| !s.is_empty());
    let max = temporal
        .max
        .as_ref()
        .map(|v| v.get(ctx))
        .filter(|s| !s.is_empty());
    let step_raw = temporal
        .step
        .as_ref()
        .map(|v| v.get(ctx))
        .filter(|s| !s.is_empty());
    let spec = TimeStep::parse(step_raw.as_deref());
    let panel_id = format!("{}-time-panel", prepared.name);

    let mut trigger = AttrBag::new()
        .attr("type", "button")
        .class(TIME_TRIGGER.default_classes())
        .attr("x-on:click", "open = !open")
        .attr("x-bind:aria-expanded", "open")
        .aria("controls", &panel_id)
        .aria("label", ctx.sdui("sdui-time-pick"));
    if !interactive {
        trigger = trigger.boolean("disabled", true);
    }

    let panel_attrs = slide_motion(AttrBag::new())
        .id(&panel_id)
        .class(TIME_PANEL.default_classes())
        .attr("x-show", "open")
        .attr("x-cloak", "");

    let mut root = AttrBag::new()
        .class(TIME_PICKER.default_classes())
        .data("livecell-key", format!("time-picker:{}", prepared.name))
        .data("livecell-time-picker", "")
        .data("kxed-time-mode", "time")
        .attr("x-data", "kxedPicker()")
        .attr("x-on:click.outside", "open = false")
        .attr("x-on:keydown.escape", "escape($event)");
    if let Some(min) = &min {
        root = root.data("kxed-time-min", min);
    }
    if let Some(max) = &max {
        root = root.data("kxed-time-max", max);
    }
    if let Some(step) = &step_raw {
        root = root.data("kxed-time-step", step);
    }
    if spec.seconds {
        root = root.data("kxed-time-seconds", "true");
    }
    let prefix = prepared.field().prefix.as_ref().map(|p| p.get(ctx));
    let suffix = prepared.field().suffix.as_ref().map(|s| s.get(ctx));
    let presets = temporal.datalist.as_ref().map(|list| list.get(ctx));
    let min_ref = min.as_deref();
    let max_ref = max.as_deref();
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
                <button ..trigger>{icons::clock()}</button>
            </div>
            <div ..panel_attrs>
                {presets.as_deref().map(|options| Lazy::new(move |s| {
                    render_presets(
                        options,
                        display,
                        min_ref,
                        max_ref,
                        interactive,
                        s,
                    );
                }))}
                {Lazy::new(|s| {
                    render_columns(
                        display,
                        min_ref,
                        max_ref,
                        spec,
                        interactive,
                        s,
                    );
                })}
                {Lazy::new(|s| render_footer(ctx, interactive, s))}
            </div>
        </div>
    });
}

pub(super) fn render_datetime_section(
    display: &str,
    step: Option<&str>,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    let time_part = display.split_once('T').map(|(_, time)| time).unwrap_or("");
    let spec = TimeStep::parse(step);
    sink.render(view! {
        <div class={CALENDAR_TIME.default_classes()}>
            {Lazy::new(|s| render_columns(time_part, None, None, spec, interactive, s))}
        </div>
    });
}
