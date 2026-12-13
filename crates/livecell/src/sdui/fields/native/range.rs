//! RangePicker：起止两个文本输入、自定义区间月历浮层与一个承载整值的隐藏载体。
//! browser runtime 的 date-range 插件负责翻月、两次点选区间并把两端拼成 `start/end` 写进载体后派发 input/change；顺序、完整性与边界由服务端规则复核。

use super::calendar::icons;
use super::range_calendar::{self, Part};
use super::range_presets::{self, RangePreset};
use super::range_value::{self, DateRange};
use crate::sdui::fields::pin_input::carrier;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{
    push_style, render_with_assets, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink,
};

const RANGE_PICKER: ElementKind = ElementKind::new("kxed-date-picker kxed-range-picker");
const DATE_RANGE: ElementKind = ElementKind::new("kxed-date-range");
const RANGE_SEPARATOR: ElementKind = ElementKind::new("kxed-date-range-separator");
const RANGE_CLEAR: ElementKind = ElementKind::new("kxed-date-range-clear");

/// 日期区间字段。
pub struct RangePicker {
    pub(crate) field: Field,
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
    pub(super) presets: Vec<RangePreset>,
    pub(super) reference_date: Option<Closure<String>>,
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
            presets: Vec::new(),
            reference_date: None,
        }
    }

    /// 字段值的 default，写法是 `YYYY-MM-DD/YYYY-MM-DD`；store 里已有取值时以 store 为准。
    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 最早可选日期。禁用浮层中越界日格，服务端另有一条规则判定开始日期不早于它。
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_form_widgets(sink);
        let (prepared, display) = self.field.bind(&self.value, ctx);
        let (control_html, control_assets) = render_with_assets(|s| {
            let ctx = prepared.ctx();
            let range = DateRange::parse(&display).unwrap_or_default();
            let min = resolved(&self.min, &ctx);
            let max = resolved(&self.max, &ctx);
            let target = ctx.item_path(&prepared.name);
            let editable = prepared.field().is_interactive(&ctx);
            let disable_start = self.disable_start.get(&ctx);
            let disable_end = self.disable_end.get(&ctx);
            let can_pick = editable && !(disable_start && disable_end);
            let visible =
                carrier::visible_attributes(&prepared).data("livecell-selected-label", &target);

            let start = Part {
                id: prepared.name.clone(),
                role: "start",
                value: range.start.clone(),
                label: self.start_label.get(&ctx),
                placeholder: resolved(&self.start_placeholder, &ctx)
                    .unwrap_or_else(|| ctx.sdui("sdui-date-from-placeholder")),
                disabled: disable_start,
                opens_panel: editable && !disable_start,
            };
            let end = Part {
                id: format!("{}-end", prepared.name),
                role: "end",
                value: range.end.clone(),
                label: self.end_label.get(&ctx),
                placeholder: resolved(&self.end_placeholder, &ctx)
                    .unwrap_or_else(|| ctx.sdui("sdui-date-to-placeholder")),
                disabled: disable_end,
                opens_panel: editable && !disable_end,
            };

            let panel_id = format!("{}-calendar", prepared.name);
            let mut trigger = AttrBag::new()
                .attr("type", "button")
                .class(ElementKind::DATE_TRIGGER.default_classes())
                .attr("x-on:click", "open = !open")
                .attr("x-bind:aria-expanded", "open")
                .aria("controls", &panel_id)
                .aria("label", ctx.sdui("sdui-calendar-open"));
            if !can_pick {
                trigger = trigger.boolean("disabled", true);
            }

            let month = range_calendar::initial_month(&range);
            let month_json = serde_json::to_string(&range_calendar::month_names(&ctx))
                .unwrap_or_else(|_| "[]".to_string());

            let mut root = AttrBag::new()
                .class(RANGE_PICKER.default_classes())
                .data("livecell-key", format!("range-picker:{}", prepared.name))
                .data("livecell-date-range", "")
                .data(
                    "kxed-range-month",
                    format!("{:04}-{:02}", month.year, month.month),
                )
                .data("kxed-range-months", month_json)
                .data("kxed-first-day", "1")
                .attr("x-data", "kxedPicker()")
                .attr("x-on:click.outside", "open = false")
                .attr("x-on:keydown.escape", "escape($event)");
            if let Some(min) = &min {
                root = root.data("kxed-range-min", min);
            }
            if let Some(max) = &max {
                root = root.data("kxed-range-max", max);
            }

            let separator_text = self.separator.get(&ctx);
            let show_clear = editable && !range.is_empty() && self.clearable.get(&ctx);
            let prefix = prepared.field().prefix.as_ref().map(|p| p.get(&ctx));
            let suffix = prepared.field().suffix.as_ref().map(|s| s.get(&ctx));
            let clear_btn = show_clear.then(|| {
                let params = serde_json::json!([target, ""]).to_string();
                let label = self.clear_label.get(&ctx);
                (label, params)
            });

            let prepared_ref = &prepared;
            let visible_ref = &visible;
            let start_ref = &start;
            let end_ref = &end;
            let range_ref = &range;
            let min_ref = min.as_deref();
            let max_ref = max.as_deref();
            let target_ref = target.as_str();
            let panel_id_ref = panel_id.as_str();
            let ctx_ref = &ctx;

            s.render(view! {
                <div ..root>
                    <div class={ElementKind::INPUT_WRAP.default_classes()}>
                        {prefix.as_deref().map(|p| view! {
                            <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(p)}</span>
                        })}
                        <div class={DATE_RANGE.default_classes()}>
                            {Lazy::new(|s| start_ref.render(visible_ref.clone(), s))}
                            <span class={RANGE_SEPARATOR.default_classes()} aria-hidden="true">{&separator_text}</span>
                            {Lazy::new(|s| end_ref.render(visible_ref.clone(), s))}
                            {clear_btn.as_ref().map(|(label, params)| view! {
                                <button
                                    type="button"
                                    class={RANGE_CLEAR.default_classes()}
                                    aria-label={label}
                                    data-kxed-range-clear=""
                                    data-livecell-click={crate::sdui::FIELD_SELECT}
                                    data-livecell-params={params}
                                    data-livecell-label=""
                                >
                                    {crate::sdui::close_icon()}
                                </button>
                            })}
                        </div>
                        <button ..trigger>{icons::open()}</button>
                        {suffix.as_deref().map(|s| view! {
                            <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(s)}</span>
                        })}
                    </div>
                    {Lazy::new(|s| carrier::carrier(prepared_ref, &range_ref.to_value(), s))}
                    {Lazy::new(|s| {
                        range_calendar::render_panel(
                            ctx_ref,
                            panel_id_ref,
                            month,
                            range_ref,
                            min_ref,
                            max_ref,
                            can_pick,
                            |s| {
                                range_presets::render_bar(
                                    self,
                                    ctx_ref,
                                    target_ref,
                                    range_ref,
                                    min_ref,
                                    max_ref,
                                    can_pick,
                                    s,
                                );
                            },
                            s,
                        );
                    })}
                </div>
            });
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
        push_style(sink, crate::sdui::style!(file: "assets/datetime.css"));
    }
}

fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    value
        .as_ref()
        .map(|closure| closure.get(ctx))
        .filter(|text| !text.is_empty())
}

field_builders!(RangePicker);
