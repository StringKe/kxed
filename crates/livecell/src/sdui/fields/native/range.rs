//! RangePicker：显示起止两段文字的触发按钮、自定义区间月历浮层与一个承载整值的隐藏载体。
//! browser runtime 的 date-range 插件负责翻月、两次点选区间并把两端拼成 `start/end` 写进载体后派发 input/change；顺序、完整性与边界由服务端规则复核。

use super::picker_input;
use super::range_calendar::{self, Part};
use super::range_presets::{self, RangePreset};
use super::range_value::{self, DateRange};
use crate::sdui::fields::choice::required_note;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, push_style, render_with_assets, view,
};

const RANGE_PICKER: ElementKind = ElementKind::new("kxed-date-picker kxed-range-picker");
const RANGE_CLEAR: ElementKind = ElementKind::new("kxed-date-range-clear");

/// 日期区间字段。
pub struct RangePicker {
    pub(crate) field: Field,
    value: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    separator: Closure<String>,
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

    closure_builders! {
        /// 输入框里起止两段文字之间的分隔文字，默认 `to`。
        separator(separator: String);
        start_placeholder(placeholder: String) => Some;
        end_placeholder(placeholder: String) => Some;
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
            let field_disabled = prepared.field().is_disabled(&ctx);
            let readonly = prepared.field().is_readonly(&ctx);
            let start_placeholder = resolved(&self.start_placeholder, &ctx)
                .unwrap_or_else(|| ctx.sdui("sdui-date-from-placeholder"));
            let end_placeholder = resolved(&self.end_placeholder, &ctx)
                .unwrap_or_else(|| ctx.sdui("sdui-date-to-placeholder"));
            let start = Part {
                role: "start",
                value: range.start.as_deref().unwrap_or_default(),
                placeholder: &start_placeholder,
                disabled: field_disabled || disable_start,
                readonly,
            };
            let end = Part {
                role: "end",
                value: range.end.as_deref().unwrap_or_default(),
                placeholder: &end_placeholder,
                disabled: field_disabled || disable_end,
                readonly,
            };
            // 清除走 `$field.select` 的乐观写值：把两端状态框一并清空。
            let part_extra = AttrBag::new().data("livecell-selected-label", &target);

            let panel_id = format!("{}-calendar", prepared.name);
            let (trigger, required_hint) = required_note(
                &prepared,
                picker_input::trigger_attributes(&prepared, &ctx, &panel_id, can_pick)
                    .boolean("disabled", disable_start && disable_end),
            );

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
                .attr("x-on:click.outside", "close()")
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
            // 清除键保持可聚焦：有键盘替代操作后照 Mantine 改成 tabindex -1 加 aria-hidden。
            let clear_btn = show_clear.then(|| {
                let extra = AttrBag::new()
                    .class(RANGE_CLEAR.default_classes())
                    .data("kxed-range-clear", "")
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data(
                        "livecell-params",
                        serde_json::json!([target, ""]).to_string(),
                    )
                    .data("livecell-label", "");
                crate::sdui::close_button(
                    self.clear_label.get(&ctx),
                    prepared.field().size.get(&ctx),
                    crate::sdui::CloseVariant::Transparent,
                    extra,
                )
            });

            let prepared_ref = &prepared;
            let start_ref = &start;
            let end_ref = &end;
            let range_ref = &range;
            let min_ref = min.as_deref();
            let max_ref = max.as_deref();
            let target_ref = target.as_str();
            let dialog = prepared.labelled(AttrBag::new().id(&panel_id).role("dialog"));
            let text_id = picker_input::text_id(&prepared);
            let dialog_ref = &dialog;
            let text_id_ref = text_id.as_str();
            let ctx_ref = &ctx;
            let separator_ref = separator_text.as_str();

            s.render(view! {
                <div ..root>
                    <div class={ElementKind::INPUT_WRAP.default_classes()}>
                        {prefix.as_deref().map(|p| view! {
                            <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(p)}</span>
                        })}
                        {Lazy::new(|s| picker_input::render_trigger(&trigger, |s| {
                            range_calendar::render_range_text(text_id_ref, start_ref, separator_ref, end_ref, s);
                        }, s))}
                        {clear_btn.as_ref()}
                        {Lazy::new(|s| start_ref.render_state(part_extra.clone(), s))}
                        {Lazy::new(|s| end_ref.render_state(part_extra.clone(), s))}
                        {suffix.as_deref().map(|s| view! {
                            <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(s)}</span>
                        })}
                    </div>
                    {Lazy::new(|s| picker_input::render_carrier(prepared_ref, &range_ref.to_value(), s))}
                    {Lazy::new(|s| {
                        range_calendar::render_panel(
                            ctx_ref,
                            dialog_ref,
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
                {PreEscaped(required_hint.as_str())}
            });
        });
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                crate::sdui::bundles::push_sdui_components(s);
                crate::sdui::bundles::push_form_widgets(s);
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
                push_style(s, crate::sdui::style!(file: "assets/datetime.css"));
            },
            sink,
        );
    }
}

fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    value
        .as_ref()
        .map(|closure| closure.get(ctx))
        .filter(|text| !text.is_empty())
}

field_builders!(RangePicker);
