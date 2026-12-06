//! 日期时间字段的共享实现：全自定义月历与时间面板渲染，彻底不产出浏览器原生日期/时间输入控件。

use super::calendar::{self, CalendarOptions};
use super::level::CalendarLevel;
use super::time_panel;
use super::tz::{self, TemporalTimezoneSource};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    Closure, ClosureCtx,
};
use crate::sdui::{Html, HtmlInput, ToHtml};

/// 三个时间字段共享的声明面。默认走自定义月历或时间面板，不再退化为浏览器原生控件。
pub(super) struct Temporal {
    pub(super) value: Closure<String>,
    pub(super) min: Option<Closure<String>>,
    pub(super) max: Option<Closure<String>>,
    pub(super) step: Option<Closure<String>>,
    pub(super) datalist: Option<Closure<Vec<String>>>,
    pub(super) level: CalendarLevel,
    pub(super) calendar: CalendarOptions,
    pub(super) timezone: Option<TemporalTimezoneSource>,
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
    /// 输入框走 type=text，用 pattern 与 placeholder 保住 ISO 形状的自由键盘输入。
    fn pattern(self, level: CalendarLevel) -> &'static str {
        match self {
            Self::Date => level.pattern(),
            Self::DateTime => r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?",
            Self::Time => r"\d{2}:\d{2}(:\d{2})?",
        }
    }

    fn placeholder_key(self, level: CalendarLevel) -> &'static str {
        match self {
            Self::Date => level.placeholder_key(),
            Self::DateTime => "sdui-datetime-pick",
            Self::Time => "sdui-time-pick",
        }
    }
}

pub(super) fn render(
    field: &Field,
    temporal: &Temporal,
    kind: TemporalKind,
    ctx: &ClosureCtx<'_>,
) -> Html {
    let (prepared, bound) = field.bind(&temporal.value, ctx);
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
    let mut input = HtmlInput::new()
        .with_attributes(prepared.control_attributes())
        .id(&prepared.name)
        .r#type("text")
        .name(&prepared.name)
        .value(&display)
        .autocomplete("off")
        .pattern(kind.pattern(temporal.level));
    // 日期时间字段选日保留当前时刻，输入框本身是值载体，由乐观写值给出，不按渲染时刻覆盖。
    if kind == TemporalKind::Date {
        input = input.data("livecell-selected-label", ctx.item_path(&prepared.name));
    }
    if prepared.field().is_interactive(&ctx) {
        input = input
            .attr("x-on:focus", "open = true")
            .attr("x-on:click", "open = true");
    }
    if prepared.field().placeholder.is_none() {
        input = input.placeholder(ctx.sdui(kind.placeholder_key(temporal.level)));
    }
    let control = match kind {
        TemporalKind::Time => {
            time_panel::picker(&prepared, &ctx, input.to_html(), temporal, &display)
        }
        TemporalKind::Date | TemporalKind::DateTime => calendar::picker(
            &prepared,
            &ctx,
            input.to_html(),
            temporal,
            kind,
            &display,
            active_tz.as_deref(),
        ),
    };
    let html = prepared
        .wrap(control, FieldChrome::Group, None)
        .style(crate::sdui::style!(file: "assets/datetime.css"));
    if matches!(kind, TemporalKind::Time | TemporalKind::DateTime) || temporal.datalist.is_some() {
        html.style(crate::sdui::style!(file: "assets/time-picker.css"))
    } else {
        html
    }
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
