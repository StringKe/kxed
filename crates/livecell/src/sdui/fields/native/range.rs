//! RangePicker：起止两个原生日期控件加一个承载整值的隐藏载体。
//! browser runtime 的 date-range 插件把两端拼成 `start/end` 写进载体后派发 input；两端的 min/max 互相约束只为手感，顺序、完整性与边界都由服务端规则复核。

use super::range_value::{self, DateRange};
use crate::sdui::fields::pin_input::carrier;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlAttributes, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

const DATE_RANGE: ElementKind = ElementKind::new("kxed-date-range");
const RANGE_SEPARATOR: ElementKind = ElementKind::new("kxed-date-range-separator");
const RANGE_CLEAR: ElementKind = ElementKind::new("kxed-date-range-clear");

/// 日期区间字段。
pub struct RangePicker {
    pub(super) field: Field,
    value: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    separator: Closure<String>,
    start_label: Closure<String>,
    end_label: Closure<String>,
    start_placeholder: Option<Closure<String>>,
    end_placeholder: Option<Closure<String>>,
    disable_start: Closure<bool>,
    disable_end: Closure<bool>,
    clearable: Closure<bool>,
    clear_label: Closure<String>,
}

impl RangePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        field
            .rules
            .push(Rule::custom_with_key("date_range", |value, ctx| {
                range_value::check_shape(value).map_err(|key| ctx.sdui(key))
            }));
        Self {
            field,
            value: Closure::value(String::new()),
            min: None,
            max: None,
            separator: crate::sdui::i18n::msg("sdui-range-to"),
            start_label: crate::sdui::i18n::msg("sdui-range-start"),
            end_label: crate::sdui::i18n::msg("sdui-range-end"),
            start_placeholder: None,
            end_placeholder: None,
            disable_start: Closure::value(false),
            disable_end: Closure::value(false),
            clearable: Closure::value(false),
            clear_label: crate::sdui::i18n::msg("sdui-clear"),
        }
    }

    /// 字段值的 default，写法是 `YYYY-MM-DD/YYYY-MM-DD`；store 里已有取值时以 store 为准。
    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 最早可选日期。写进开始控件的 min，服务端另有一条规则判定开始日期不早于它。
    pub fn min(mut self, min: impl IntoClosure<String>) -> Self {
        let min = min.into_closure();
        let bound = min.clone();
        self.field.rules.push(Rule::custom_with_key(
            "date_range_min",
            move |value, ctx| {
                let floor = bound.get(ctx);
                match range_value::endpoints(value).start {
                    Some(start) if !floor.is_empty() && start < floor => {
                        Err(ctx.sdui_with("sdui-rule-date-before", &[("date", floor.into())]))
                    }
                    _ => Ok(()),
                }
            },
        ));
        self.min = Some(min);
        self
    }

    pub fn max(mut self, max: impl IntoClosure<String>) -> Self {
        let max = max.into_closure();
        let bound = max.clone();
        self.field.rules.push(Rule::custom_with_key(
            "date_range_max",
            move |value, ctx| {
                let ceiling = bound.get(ctx);
                match range_value::endpoints(value).end {
                    Some(end) if !ceiling.is_empty() && end > ceiling => {
                        Err(ctx.sdui_with("sdui-rule-date-after", &[("date", ceiling.into())]))
                    }
                    _ => Ok(()),
                }
            },
        ));
        self.max = Some(max);
        self
    }

    /// 两个控件之间的可见分隔文字，默认 `to`。
    pub fn separator(mut self, separator: impl IntoClosure<String>) -> Self {
        self.separator = separator.into_closure();
        self
    }

    /// 两个控件各自的可访问名：外层 label 只关联开始控件。
    pub fn start_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.start_label = label.into_closure();
        self
    }

    pub fn end_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.end_label = label.into_closure();
        self
    }

    pub fn start_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.start_placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn end_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.end_placeholder = Some(placeholder.into_closure());
        self
    }

    /// 只禁用一端；整字段禁用用 `disabled`。
    pub fn disabled_start_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disable_start = disabled.into_closure();
        self
    }

    pub fn disabled_end_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disable_end = disabled.into_closure();
        self
    }

    pub fn clearable(self) -> Self {
        self.clearable_if(true)
    }

    /// 有值且可编辑时渲染清空按钮，点击以 `$field.select` 把字段写成空串。
    pub fn clearable_if(mut self, clearable: impl IntoClosure<bool>) -> Self {
        self.clearable = clearable.into_closure();
        self
    }

    pub fn clear_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.clear_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, display) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let range = DateRange::parse(&display).unwrap_or_default();
        let min = resolved(&self.min, &ctx);
        let max = resolved(&self.max, &ctx);
        let target = ctx.item_path(&prepared.name);
        let visible =
            carrier::visible_attributes(&prepared).data("livecell-selected-label", &target);
        let start = Part {
            id: prepared.name.clone(),
            role: "start",
            value: range.start.clone(),
            label: self.start_label.get(&ctx),
            placeholder: resolved(&self.start_placeholder, &ctx),
            min: min.clone(),
            max: earlier(range.end.clone(), max.clone()),
            disabled: self.disable_start.get(&ctx),
        };
        let end = Part {
            id: format!("{}-end", prepared.name),
            role: "end",
            value: range.end.clone(),
            label: self.end_label.get(&ctx),
            placeholder: resolved(&self.end_placeholder, &ctx),
            min: later(range.start.clone(), min.clone()),
            max: max.clone(),
            disabled: self.disable_end.get(&ctx),
        };
        let mut control = HtmlDiv::new()
            .class(DATE_RANGE.default_classes())
            .data("livecell-date-range", "")
            .child(start.render(visible.clone()))
            .child(
                HtmlSpan::new()
                    .class(RANGE_SEPARATOR.default_classes())
                    .aria("hidden", "true")
                    .child(Html::text(&self.separator.get(&ctx))),
            )
            .child(end.render(visible));
        if let Some(min) = &min {
            control = control.data("kxed-range-min", min);
        }
        if let Some(max) = &max {
            control = control.data("kxed-range-max", max);
        }
        let editable = prepared.field().is_interactive(&ctx);
        if editable && !range.is_empty() && self.clearable.get(&ctx) {
            let params = serde_json::json!([target, ""]);
            control = control.child(
                HtmlButton::new()
                    .r#type("button")
                    .class(RANGE_CLEAR.default_classes())
                    .aria("label", self.clear_label.get(&ctx))
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data("livecell-params", params.to_string())
                    .data("livecell-label", "")
                    .child(crate::sdui::close_icon()),
            );
        }
        let control = control
            .child(carrier::carrier(&prepared, &range.to_value()))
            .to_html();
        prepared
            .wrap(control, FieldChrome::Input, None)
            .style(crate::sdui::style!(file: "assets/datetime.css"))
    }
}

/// 一端控件。只带编辑面属性，`name` 与 wire 契约都在载体上，表单提交因此只出现一次整值。
struct Part {
    id: String,
    role: &'static str,
    value: Option<String>,
    label: String,
    placeholder: Option<String>,
    min: Option<String>,
    max: Option<String>,
    disabled: bool,
}

impl Part {
    fn render(self, attributes: HtmlAttributes) -> Html {
        let mut input = HtmlInput::new()
            .with_attributes(attributes)
            .id(self.id)
            .r#type("date")
            .value(self.value.unwrap_or_default())
            .aria("label", self.label)
            .data("kxed-range-part", self.role);
        if let Some(placeholder) = self.placeholder {
            input = input.placeholder(placeholder);
        }
        if let Some(min) = self.min {
            input = input.min(min);
        }
        if let Some(max) = self.max {
            input = input.max(max);
        }
        if self.disabled {
            input = input.disabled();
        }
        input.to_html()
    }
}

fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    value
        .as_ref()
        .map(|closure| closure.get(ctx))
        .filter(|text| !text.is_empty())
}

/// 规范 ISO 日期的字典序就是时间序，两端约束因此直接比字符串。
fn earlier(left: Option<String>, right: Option<String>) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

fn later(left: Option<String>, right: Option<String>) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (left, right) => left.or(right),
    }
}

field_builders!(RangePicker);
