//! 自定义时间选择面板：供 `TimePicker` 独立浮层与 `DateTimePicker` 月历底部时间区共用。
//! 彻底不渲染浏览器原生 `<input type="time">` 与 `<datalist>`，由 `custom-color-time.ts` 委托点击合成时间写回文本框。

use super::calendar::icons;
use super::temporal::Temporal;
use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::{ClosureCtx, ElementKind, PreparedField};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};

const TIME_PICKER: ElementKind = ElementKind::new("kxed-date-picker kxed-time-picker");
const TIME_TRIGGER: ElementKind = ElementKind::new("kxed-date-trigger kxed-time-trigger");
const TIME_PANEL: ElementKind = ElementKind::new("kxed-picker-popup kxed-time-panel");
const TIME_PRESETS: ElementKind = ElementKind::new("kxed-time-presets");
const TIME_PRESET: ElementKind = ElementKind::new("kxed-time-preset");
const TIME_COLUMNS: ElementKind = ElementKind::new("kxed-time-columns");
const TIME_COL: ElementKind = ElementKind::new("kxed-time-col");
const TIME_COL_HEAD: ElementKind = ElementKind::new("kxed-time-col-head");
const TIME_COL_LIST: ElementKind = ElementKind::new("kxed-time-col-list");
const TIME_CELL: ElementKind = ElementKind::new("kxed-time-cell");
const TIME_FOOTER: ElementKind = ElementKind::new("kxed-time-footer");
const TIME_DONE: ElementKind = ElementKind::new("kxed-time-done");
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

/// 声明了候选列表时渲染快捷芯片条；越界项禁用，空列表不输出任何节点。
pub(super) fn render_presets(
    options: &[String],
    display: &str,
    min: Option<&str>,
    max: Option<&str>,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    if options.is_empty() {
        return;
    }
    let min_s = min.and_then(parse_secs);
    let max_s = max.and_then(parse_secs);
    let buttons: Vec<(usize, AttrBag, &str)> = options
        .iter()
        .enumerate()
        .map(|(idx, option)| {
            let out_of_bounds = parse_secs(option).is_some_and(|secs| {
                min_s.is_some_and(|lo| secs < lo) || max_s.is_some_and(|hi| secs > hi)
            });
            let mut button = AttrBag::new()
                .attr("type", "button")
                .class(TIME_PRESET.default_classes())
                .aria("selected", if option == display { "true" } else { "false" })
                .data("kxed-time-preset", option)
                .attr("x-on:click", "open = false");
            if !interactive || out_of_bounds {
                button = button.boolean("disabled", true);
            }
            (idx, button, option.as_str())
        })
        .collect();
    sink.render(view! {
        <div class={TIME_PRESETS.default_classes()}>
            @for (idx, button, option) in &buttons key=*idx {
                <button ..button>{*option}</button>
            }
        </div>
    });
}

fn render_columns(
    display_time: &str,
    min: Option<&str>,
    max: Option<&str>,
    spec: TimeStep,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    let (cur_h, cur_m, cur_s) = parse_hms(display_time);
    let min_s = min.and_then(parse_secs);
    let max_s = max.and_then(parse_secs);
    sink.render(view! {
        <div class={TIME_COLUMNS.default_classes()}>
            {Lazy::new(|s| {
                render_column("HH", s, |s| {
                    for hour in 0..24_u32 {
                        let blocked = range_blocked(hour * 3600, hour * 3600 + 3599, min_s, max_s);
                        render_cell("hour", hour, cur_h == Some(hour), !interactive || blocked, s);
                    }
                });
                render_column("MM", s, |s| {
                    for minute in (0..60_u32).step_by(spec.minute_step as usize) {
                        let blocked = match cur_h {
                            Some(hour) => {
                                let start = hour * 3600 + minute * 60;
                                range_blocked(start, start + 59, min_s, max_s)
                            }
                            None => (0..24_u32).all(|hour| {
                                let start = hour * 3600 + minute * 60;
                                range_blocked(start, start + 59, min_s, max_s)
                            }),
                        };
                        render_cell(
                            "minute",
                            minute,
                            cur_m == Some(minute),
                            !interactive || blocked,
                            s,
                        );
                    }
                });
                if spec.seconds {
                    render_column("SS", s, |s| {
                        for second in (0..60_u32).step_by(spec.second_step as usize) {
                            let blocked = match (cur_h, cur_m) {
                                (Some(hour), Some(minute)) => {
                                    let at = hour * 3600 + minute * 60 + second;
                                    range_blocked(at, at, min_s, max_s)
                                }
                                _ => false,
                            };
                            render_cell(
                                "second",
                                second,
                                cur_s == Some(second),
                                !interactive || blocked,
                                s,
                            );
                        }
                    });
                }
            })}
        </div>
    });
}

fn render_column(
    heading: &str,
    sink: &mut RenderSink<'_>,
    items: impl Fn(&mut RenderSink<'_>),
) {
    sink.render(view! {
        <div class={TIME_COL.default_classes()}>
            <span class={TIME_COL_HEAD.default_classes()} aria-hidden="true">{heading}</span>
            <div class={TIME_COL_LIST.default_classes()}>
                {Lazy::new(|s| items(s))}
            </div>
        </div>
    });
}

fn render_cell(
    part: &str,
    value: u32,
    selected: bool,
    disabled: bool,
    sink: &mut RenderSink<'_>,
) {
    let text = format!("{value:02}");
    sink.render(view! {
        <button
            type="button"
            class={TIME_CELL.default_classes()}
            data-kxed-time-part={part}
            data-kxed-time-value={&text}
            aria-selected={if selected { "true" } else { "false" }}
            disabled={disabled}
        >
            {&text}
        </button>
    });
}

fn render_footer(ctx: &ClosureCtx<'_>, interactive: bool, sink: &mut RenderSink<'_>) {
    let label = ctx.sdui("sdui-confirm");
    sink.render(view! {
        <div class={TIME_FOOTER.default_classes()}>
            <button
                type="button"
                class={TIME_DONE.default_classes()}
                x-on:click="open = false"
                disabled={!interactive}
            >
                {&label}
            </button>
        </div>
    });
}

fn range_blocked(start: u32, end: u32, min: Option<u32>, max: Option<u32>) -> bool {
    min.is_some_and(|lo| end < lo) || max.is_some_and(|hi| start > hi)
}

fn parse_hms(text: &str) -> (Option<u32>, Option<u32>, Option<u32>) {
    let mut parts = text.trim().split(':');
    let hour = parts
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v < 24);
    let minute = parts
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v < 60);
    let second = parts
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v < 60);
    (hour, minute, second)
}

fn parse_secs(text: &str) -> Option<u32> {
    let (Some(hour), Some(minute), second) = parse_hms(text) else {
        return None;
    };
    Some(hour * 3600 + minute * 60 + second.unwrap_or(0))
}

