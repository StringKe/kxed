//! 日期时间字段的共享实现：原生 input 属性面与月历模式的分派。
//! 三个字段类型只是 `TemporalKind` 不同，声明面与渲染路径完全共用。

use super::calendar::{self, CalendarOptions};
use super::level::CalendarLevel;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    Closure, ClosureCtx,
};
use crate::sdui::{Html, HtmlDatalist, HtmlInput, HtmlOption, ToHtml};

/// 三个时间字段共享的声明面。`native` 为假时改用服务端月历，此时 min/max 不写进 input，而是交给月历判定哪些日格可点。
pub(super) struct Temporal {
    pub(super) value: Closure<String>,
    pub(super) min: Option<Closure<String>>,
    pub(super) max: Option<Closure<String>>,
    pub(super) step: Option<Closure<String>>,
    pub(super) datalist: Option<Closure<Vec<String>>>,
    pub(super) native: Closure<bool>,
    /// 只有 `DatePicker` 能改；粒度不是日时没有可用的原生控件，因此总是走月历。
    pub(super) level: CalendarLevel,
    pub(super) calendar: CalendarOptions,
}

impl Temporal {
    pub(super) fn new() -> Self {
        Self {
            value: Closure::value(String::new()),
            min: None,
            max: None,
            step: None,
            datalist: None,
            native: Closure::value(true),
            level: CalendarLevel::Day,
            calendar: CalendarOptions::new(),
        }
    }
}

/// 时间字段的三种形态。`Time` 没有月历模式：一天之内的取值没有月历可排。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TemporalKind {
    Date,
    DateTime,
    Time,
}

impl TemporalKind {
    pub(super) fn input_type(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::DateTime => "datetime-local",
            Self::Time => "time",
        }
    }

    pub(super) fn supports_calendar(self) -> bool {
        !matches!(self, Self::Time)
    }

    /// 月历模式下 input 退回 type=text，用 pattern 与 placeholder 保住 ISO 形状的键盘输入。
    fn pattern(self, level: CalendarLevel) -> &'static str {
        match self {
            Self::Date => level.pattern(),
            Self::DateTime => r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?",
            Self::Time => r"\d{2}:\d{2}(:\d{2})?",
        }
    }

    /// 占位文案的 i18n key：中文界面不出现 ISO 形状与字面量 `T`，输入格式由 `pattern` 校验。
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
    let (prepared, display) = field.bind(&temporal.value, ctx);
    let ctx = prepared.ctx();
    let calendar_mode = kind.supports_calendar()
        && (temporal.level != CalendarLevel::Day || !temporal.native.get(&ctx));
    let mut input = HtmlInput::new()
        .with_attributes(prepared.control_attributes())
        .id(&prepared.name)
        .r#type(if calendar_mode {
            "text"
        } else {
            kind.input_type()
        })
        .name(&prepared.name)
        .value(&display);
    if calendar_mode {
        input = input
            .autocomplete("off")
            .pattern(kind.pattern(temporal.level));
        // 日期时间字段选日保留当前时刻，输入框本身是值载体，由乐观写值给出，不按渲染时刻覆盖。
        if kind != TemporalKind::DateTime {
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
    } else {
        if let Some(min) = &temporal.min {
            input = input.min(min.get(&ctx));
        }
        if let Some(max) = &temporal.max {
            input = input.max(max.get(&ctx));
        }
        if let Some(step) = &temporal.step {
            input = input.step(step.get(&ctx));
        }
    }
    let list = options_list(&prepared.name, temporal, &ctx);
    if list.is_some() {
        input = input.list(format!("{}-options", prepared.name));
    }
    let list = list.unwrap_or_default();
    let control = if calendar_mode {
        calendar::picker(
            &prepared,
            &ctx,
            input.to_html(),
            list,
            temporal,
            kind,
            &display,
        )
    } else {
        Html::fragment([input.to_html(), list])
    };
    let chrome = if calendar_mode {
        FieldChrome::Group
    } else {
        FieldChrome::Input
    };
    prepared
        .wrap(control, chrome, None)
        .style(crate::sdui::style!(file: "assets/datetime.css"))
}

/// 声明了候选值才渲染 `<datalist>`：空 datalist 会让部分浏览器给出空下拉。
fn options_list(name: &str, temporal: &Temporal, ctx: &ClosureCtx<'_>) -> Option<Html> {
    let options = temporal.datalist.as_ref()?.get(ctx);
    if options.is_empty() {
        return None;
    }
    Some(
        HtmlDatalist::new()
            .id(format!("{name}-options"))
            .children(
                options
                    .into_iter()
                    .map(|option| HtmlOption::new().value(option).to_html()),
            )
            .to_html(),
    )
}
