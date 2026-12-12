use super::TimeStep;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};

const TIME_PRESETS: ElementKind = ElementKind::new("kxed-time-presets");
const TIME_PRESET: ElementKind = ElementKind::new("kxed-time-preset");
const TIME_COLUMNS: ElementKind = ElementKind::new("kxed-time-columns");
const TIME_COL: ElementKind = ElementKind::new("kxed-time-col");
const TIME_COL_HEAD: ElementKind = ElementKind::new("kxed-time-col-head");
const TIME_COL_LIST: ElementKind = ElementKind::new("kxed-time-col-list");
const TIME_CELL: ElementKind = ElementKind::new("kxed-time-cell");
const TIME_FOOTER: ElementKind = ElementKind::new("kxed-time-footer");
const TIME_DONE: ElementKind = ElementKind::new("kxed-time-done");

/// 声明了候选列表时渲染快捷芯片条；越界项禁用，空列表不输出任何节点。
pub(crate) fn render_presets(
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

pub(super) fn render_columns(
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

fn render_column(heading: &str, sink: &mut RenderSink<'_>, items: impl Fn(&mut RenderSink<'_>)) {
    sink.render(view! {
        <div class={TIME_COL.default_classes()}>
            <span class={TIME_COL_HEAD.default_classes()} aria-hidden="true">{heading}</span>
            <div class={TIME_COL_LIST.default_classes()}>
                {Lazy::new(|s| items(s))}
            </div>
        </div>
    });
}

fn render_cell(part: &str, value: u32, selected: bool, disabled: bool, sink: &mut RenderSink<'_>) {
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

pub(super) fn render_footer(ctx: &ClosureCtx<'_>, interactive: bool, sink: &mut RenderSink<'_>) {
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
