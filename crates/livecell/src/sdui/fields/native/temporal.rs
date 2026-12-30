//! 日期时间字段的共享实现：输入框是打开浮层的按钮，浮层是自定义月历或时间面板，不产出浏览器原生日期/时间控件。

use super::calendar::{self, CalendarOptions};
use super::level::CalendarLevel;
use super::picker_input;
use super::time_panel;
use super::tz::{self, TemporalTimezoneSource};
use crate::sdui::fields::choice::required_note;
use crate::sdui::schema::{
    Closure, ClosureCtx,
    field::{Field, FieldChrome},
};
use crate::sdui::{RenderSink, push_style, render_with_assets, view};

/// 三个时间字段共享的声明面。走自定义月历或时间面板，不用浏览器原生控件。
pub(super) struct Temporal {
    pub(super) value: Closure<String>,
    pub(super) min: Option<Closure<String>>,
    pub(super) max: Option<Closure<String>>,
    pub(super) step: Option<Closure<String>>,
    pub(super) datalist: Option<Closure<Vec<String>>>,
    pub(super) level: CalendarLevel,
    pub(super) calendar: CalendarOptions,
    pub(super) timezone: Option<TemporalTimezoneSource>,
    pub(super) clearable: Closure<bool>,
    pub(super) clear_label: Closure<String>,
}

impl Temporal {
    pub(super) fn new() -> Self {
        Self {
            value: Closure::value(String::new()),
            min: None,
            max: None,
            step: None,
            datalist: None,
            level: CalendarLevel::Day,
            calendar: CalendarOptions::new(),
            timezone: None,
            clearable: Closure::value(false),
            clear_label: crate::sdui::i18n::msg("sdui-clear"),
        }
    }
}

/// 时间字段的三种形态：日期、日期时间与纯时间，分别渲染自定义月历、月历+时间区与时间面板。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TemporalKind {
    Date,
    DateTime,
    Time,
}

impl TemporalKind {
    fn placeholder_key(self, level: CalendarLevel) -> &'static str {
        match self {
            Self::Date => level.placeholder_key(),
            Self::DateTime => "sdui-datetime-pick",
            Self::Time => "sdui-time-pick",
        }
    }

    /// 可见文字的唯一出处。日期（含月、年粒度）与时间按值原样显示；日期时间照服务端时间正文 `Y-m-d H:i[:s]`，与表格、详情里的时间同形。
    pub(super) fn display_text(self, value: &str) -> String {
        match self {
            Self::DateTime => crate::sdui::value::standard_date_time(value),
            Self::Date | Self::Time => value.to_string(),
        }
    }
}

pub(super) fn render(
    field: &Field,
    temporal: &Temporal,
    kind: TemporalKind,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let (prepared, bound) = field.bind(&temporal.value, ctx);
    let (control_html, control_assets) = render_with_assets(|s| {
        let ctx = prepared.ctx();
        let active_tz = resolve_active_tz(temporal, kind, &ctx);
        let display = match active_tz.as_deref() {
            Some(iana) if kind == TemporalKind::DateTime => {
                let step_raw = temporal.step.as_ref().map(|step| step.get(&ctx));
                let with_seconds = time_panel::TimeStep::parse(step_raw.as_deref()).seconds;
                tz::utc_iso_to_local_datetime(iana, &bound, with_seconds).unwrap_or(bound)
            }
            Some(iana) if kind == TemporalKind::Date => {
                tz::utc_iso_to_local_date(iana, &bound).unwrap_or(bound)
            }
            _ => bound,
        };
        let panel_id = match kind {
            TemporalKind::Time => format!("{}-time-panel", prepared.name),
            TemporalKind::Date | TemporalKind::DateTime => format!("{}-calendar", prepared.name),
        };
        let interactive = prepared.field().is_interactive(&ctx);
        let (trigger, required_hint) = required_note(
            &prepared,
            picker_input::trigger_attributes(&prepared, &ctx, &panel_id, interactive),
        );
        let placeholder = prepared
            .field()
            .placeholder
            .as_ref()
            .map(|text| text.get(&ctx))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| ctx.sdui(kind.placeholder_key(temporal.level)));
        let text = kind.display_text(&display);
        // 日期时间选日的乐观文字要带上当前时刻，由浏览器按载体值重画，不按渲染时刻覆盖。
        let label_path = (kind == TemporalKind::Date).then(|| ctx.item_path(&prepared.name));
        let text_id = picker_input::text_id(&prepared);
        let target = ctx.item_path(&prepared.name);
        let clear_label = (interactive && !display.is_empty() && temporal.clearable.get(&ctx))
            .then(|| temporal.clear_label.get(&ctx));
        let render_input = |s: &mut RenderSink<'_>| {
            picker_input::render_trigger(
                &trigger,
                |s| {
                    picker_input::render_text(
                        &text_id,
                        &text,
                        &placeholder,
                        label_path.as_deref(),
                        s,
                    );
                },
                s,
            );
            // 样式按紧邻触发按钮定位清空键，它必须排在载体之前。
            if let Some(label) = &clear_label {
                let button = picker_input::clear_button(
                    &prepared,
                    &ctx,
                    &target,
                    label.clone(),
                    &placeholder,
                    "kxed-temporal-clear",
                );
                s.render(view! { {&button} });
            }
            picker_input::render_carrier(&prepared, &display, s);
        };
        match kind {
            TemporalKind::Time => {
                time_panel::render_picker(
                    &prepared,
                    &ctx,
                    render_input,
                    temporal,
                    &display,
                    &panel_id,
                    s,
                );
            }
            TemporalKind::Date | TemporalKind::DateTime => {
                calendar::render_picker(
                    &prepared,
                    &ctx,
                    render_input,
                    temporal,
                    kind,
                    &display,
                    active_tz.as_deref(),
                    &panel_id,
                    s,
                );
            }
        }
        s.buf.push_raw(&required_hint);
    });
    prepared.wrap_control(
        FieldChrome::Group,
        |s| {
            s.buf.push_raw(&control_html);
            s.merge_assets(&control_assets);
            push_style(s, crate::sdui::style!(file: "assets/datetime.css"));
            if matches!(kind, TemporalKind::Time | TemporalKind::DateTime)
                || temporal.datalist.is_some()
            {
                push_style(s, crate::sdui::style!(file: "assets/time-picker.css"));
            }
        },
        sink,
    );
}

fn resolve_active_tz(
    temporal: &Temporal,
    kind: TemporalKind,
    ctx: &ClosureCtx<'_>,
) -> Option<String> {
    let source = temporal.timezone.as_ref()?;
    let eligible = kind == TemporalKind::DateTime
        || (kind == TemporalKind::Date && temporal.level == CalendarLevel::Day);
    eligible.then(|| tz::resolve_iana(source, ctx))
}
