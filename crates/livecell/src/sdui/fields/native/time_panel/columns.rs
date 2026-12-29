use super::TimeStep;
use crate::sdui::fields::native::picker_input::tab_stop;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};

const TIME_PRESETS: ElementKind = ElementKind::new("kxed-time-presets");
const TIME_PRESET: ElementKind = ElementKind::new("kxed-time-preset");
const TIME_COLUMNS: ElementKind = ElementKind::new("kxed-time-columns");
const TIME_COL: ElementKind = ElementKind::new("kxed-time-col");
const TIME_COL_LIST: ElementKind = ElementKind::new("kxed-time-col-list");
const TIME_CELL: ElementKind = ElementKind::new("kxed-time-cell");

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
                .aria("pressed", if option == display { "true" } else { "false" })
                .data("kxed-time-preset", option)
                .attr("x-on:click", "close()");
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
    ctx: &ClosureCtx<'_>,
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
    let hours: Vec<(u32, bool)> = (0..24_u32)
        .map(|hour| {
            let blocked = range_blocked(hour * 3600, hour * 3600 + 3599, min_s, max_s);
            (hour, !interactive || blocked)
        })
        .collect();
    let minutes: Vec<(u32, bool)> = (0..60_u32)
        .step_by(spec.minute_step as usize)
        .map(|minute| {
            let minute_blocked = |hour: u32| {
                let start = hour * 3600 + minute * 60;
                range_blocked(start, start + 59, min_s, max_s)
            };
            let blocked = match cur_h {
                Some(hour) => minute_blocked(hour),
                None => (0..24_u32).all(minute_blocked),
            };
            (minute, !interactive || blocked)
        })
        .collect();
    let seconds: Vec<(u32, bool)> = (0..60_u32)
        .step_by(spec.second_step as usize)
        .map(|second| {
            let blocked = match (cur_h, cur_m) {
                (Some(hour), Some(minute)) => {
                    let at = hour * 3600 + minute * 60 + second;
                    range_blocked(at, at, min_s, max_s)
                }
                _ => false,
            };
            (second, !interactive || blocked)
        })
        .collect();
    let [hour_label, minute_label, second_label] =
        ["sdui-time-hour", "sdui-time-minute", "sdui-time-second"].map(|key| ctx.sdui(key));
    sink.render(view! {
        <div class={TIME_COLUMNS.default_classes()}>
            {Lazy::new(|s| {
                render_column("hour", &hour_label, &hours, cur_h, s);
                render_column("minute", &minute_label, &minutes, cur_m, s);
                if spec.seconds {
                    render_column("second", &second_label, &seconds, cur_s, s);
                }
            })}
        </div>
    });
}

/// 每列各有一个 Tab 停靠点（已选或第一个可用），列内由方向键移动。
fn render_column(
    part: &str,
    label: &str,
    cells: &[(u32, bool)],
    current: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    let stop = tab_stop(cells.iter().copied(), current, None);
    sink.render(view! {
        <div class={TIME_COL.default_classes()}>
            <div role="listbox" aria-label={label} class={TIME_COL_LIST.default_classes()}>
                {Lazy::new(|s| {
                    for (value, blocked) in cells {
                        let selected = current == Some(*value);
                        render_cell(part, *value, selected, *blocked, stop == Some(*value), s);
                    }
                })}
            </div>
        </div>
    });
}

fn render_cell(
    part: &str,
    value: u32,
    selected: bool,
    disabled: bool,
    stop: bool,
    sink: &mut RenderSink<'_>,
) {
    let text = format!("{value:02}");
    let tab = if stop { "0" } else { "-1" };
    sink.render(view! {
        <button
            type="button"
            role="option"
            class={TIME_CELL.default_classes()}
            data-kxed-time-part={part}
            data-kxed-time-value={&text}
            aria-selected={if selected { "true" } else { "false" }}
            tabindex={tab}
            disabled={disabled}
        >
            {&text}
        </button>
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
