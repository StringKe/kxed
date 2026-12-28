use super::choice::{
    FALSE_VALUE, GridDirection, OptionGrid, TRUE_VALUE, apply_grid, boolean_value, choice_style,
};
use crate::sdui::overlay::tooltip_id;
use crate::sdui::schema::{
    ChoiceControlKind, Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsrExt, Tooltip, render_with_assets,
    view,
};
use std::collections::BTreeMap;

pub struct ToggleButtonOption {
    value: Closure<String>,
    label: Closure<String>,
    disabled: Closure<bool>,
}

impl ToggleButtonOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            disabled: Closure::value(false),
        }
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

pub struct ToggleButtons {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    values: Closure<Vec<String>>,
    options: Vec<ToggleButtonOption>,
    multiple: Closure<bool>,
    colors: BTreeMap<String, Color>,
    icons: BTreeMap<String, Closure<PreEscaped<String>>>,
    tooltips: BTreeMap<String, Closure<String>>,
    hidden_button_labels: Closure<bool>,
    grouped: Closure<bool>,
    grid: OptionGrid,
    boolean: bool,
}

impl ToggleButtons {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TOGGLE_BUTTONS);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            value: None,
            values: Closure::value(Vec::new()),
            options: Vec::new(),
            multiple: Closure::value(false),
            colors: BTreeMap::new(),
            icons: BTreeMap::new(),
            tooltips: BTreeMap::new(),
            hidden_button_labels: Closure::value(false),
            grouped: Closure::value(false),
            grid: OptionGrid::default(),
            boolean: false,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    pub fn values(mut self, values: impl IntoClosure<Vec<String>>) -> Self {
        self.values = values.into_closure();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = ToggleButtonOption>) -> Self {
        let options: Vec<_> = options.into_iter().collect();
        self.field
            .label_options(options.iter().map(|option| (&option.value, &option.label)));
        self.options.extend(options);
        self
    }

    /// 按选项值上色。语义 class 写在 `<label>` 上，选中态取角色变量，因此新增语义色不必改动本字段。
    pub fn colors<K: Into<String>>(mut self, colors: impl IntoIterator<Item = (K, Color)>) -> Self {
        self.colors.extend(
            colors
                .into_iter()
                .map(|(value, color)| (value.into(), color)),
        );
        self
    }

    /// 按选项值配图标，排在文案之前，对辅助技术隐藏。
    pub fn icons<K: Into<String>, V: IntoClosure<PreEscaped<String>>>(
        mut self,
        icons: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        self.icons.extend(
            icons
                .into_iter()
                .map(|(value, icon)| (value.into(), icon.into_closure())),
        );
        self
    }

    /// 按选项值配 title 提示。
    pub fn tooltips<K: Into<String>, V: IntoClosure<String>>(
        mut self,
        tooltips: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        self.tooltips.extend(
            tooltips
                .into_iter()
                .map(|(value, tooltip)| (value.into(), tooltip.into_closure())),
        );
        self
    }

    /// 只留图标：文案改成屏幕阅读器可见，因此按钮仍有可读名字。
    pub fn hidden_button_labels(self) -> Self {
        self.hidden_button_labels_if(true)
    }

    pub fn hidden_button_labels_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        self.hidden_button_labels = hidden.into_closure();
        self
    }

    /// 紧凑连排：按钮之间不留缝，只有两端保留圆角。
    pub fn grouped(self) -> Self {
        self.grouped_if(true)
    }

    pub fn grouped_if(mut self, grouped: impl IntoClosure<bool>) -> Self {
        self.grouped = grouped.into_closure();
        self
    }

    /// 选项分成几列排布。列数缺省时按 flex 自然折行，输出不带任何栅格属性。
    pub fn columns(mut self, columns: impl IntoClosure<u16>) -> Self {
        self.grid.set_columns(columns);
        self
    }

    /// 多列时的填充顺序，默认逐行铺开。
    pub fn grid_direction(mut self, direction: GridDirection) -> Self {
        self.grid.set_direction(direction);
        self
    }

    pub fn boolean(self) -> Self {
        self.boolean_labels(
            crate::sdui::i18n::msg("sdui-yes"),
            crate::sdui::i18n::msg("sdui-no"),
        )
    }

    /// 自定义真假两项文案的布尔选择。取值固定是 "1" 与 "0"，与 Radio、Toggle 同一组真值；配色只在作者没有指定该值的颜色时才补默认。
    pub fn boolean_labels(
        mut self,
        true_label: impl IntoClosure<String>,
        false_label: impl IntoClosure<String>,
    ) -> Self {
        self.boolean = true;
        self.colors
            .entry(TRUE_VALUE.to_string())
            .or_insert(Color::Success);
        self.colors
            .entry(FALSE_VALUE.to_string())
            .or_insert(Color::Danger);
        self.options([
            ToggleButtonOption::new(TRUE_VALUE, true_label),
            ToggleButtonOption::new(FALSE_VALUE, false_label),
        ])
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.multiple = multiple.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, selected) = self.field.bind_choice_values(
            ctx,
            |c| self.multiple.get(c),
            |c| self.declared_values(c),
        );
        let selected = self.normalized(selected);
        let prepared = prepared.with_state(selected.join(","));
        let (control_html, control_assets) = render_with_assets(|s| {
            let ctx = prepared.ctx();
            let multiple = self.multiple.get(&ctx);
            let kind = if multiple {
                ChoiceControlKind::Checkbox
            } else {
                ChoiceControlKind::Radio
            };
            let hidden_labels = self.hidden_button_labels.get(&ctx);
            let base_attrs = prepared.choice_control_attributes(kind);
            if multiple {
                prepared.register_options(self.options.iter().map(|option| option.value.get(&ctx)));
            }
            let mut group = prepared
                .labelled(AttrBag::new())
                .class(ElementKind::TOGGLE_BUTTONS.default_classes())
                .role("group");
            if self.grouped.get(&ctx) {
                group = group.class(ElementKind::TOGGLE_BUTTONS_GROUPED.default_classes());
            }
            group = apply_grid(group, &self.grid, &ctx, self.options.len(), 0);
            let prepared_ref = &prepared;
            let ctx_ref = &ctx;
            let base_attrs_ref = &base_attrs;
            let selected_ref = &selected;
            s.render(view! {
                <div ..group>
                    {Lazy::new(|s| {
                        for (index, option) in self.options.iter().enumerate() {
                            let value = option.value.get(ctx_ref);
                            let id = format!("{}-{index}", prepared_ref.name);
                            let mut input = base_attrs_ref
                                .clone()
                                .id(&id)
                                .attr("type", if multiple { "checkbox" } else { "radio" })
                                .name(&prepared_ref.name)
                                .attr("value", &value);
                            if multiple {
                                input = input.data("livecell-value", "array");
                            } else if self.boolean {
                                input = input.data("livecell-value", "boolean");
                            }
                            if selected_ref.iter().any(|item| item == &value) {
                                input = input.boolean("checked", true);
                            }
                            if option.disabled.get(ctx_ref) {
                                input = input.boolean("disabled", true);
                            }
                            let tooltip_key = format!("{id}-tooltip");
                            let tooltip = self
                                .tooltips
                                .get(&value)
                                .map(|tooltip| tooltip.get(ctx_ref))
                                .filter(|tooltip| !tooltip.is_empty());
                            if tooltip.is_some() {
                                let mut described = prepared_ref.described_by(ctx_ref);
                                described.push(tooltip_id(&tooltip_key));
                                input = input.aria("describedby", described.join(" "));
                            }
                            let mut item_attrs = AttrBag::new()
                                .class(ElementKind::TOGGLE_BUTTON.default_classes())
                                .attr("for", &id)
                                .data("livecell-key", format!("option:{}:{value}", prepared_ref.name));
                            if let Some(color) = self.colors.get(&value) {
                                item_attrs = item_attrs.class(color.class());
                            }
                            let label = option.label.get(ctx_ref);
                            // 说明包在 label 外：面板若进了 label，按钮样式的 span 选择器会把它画成按钮。
                            if let Some(tooltip) = tooltip {
                                let item_html = view! {
                                    <label ..item_attrs>
                                        <input ..input>
                                        {Lazy::new(|s| self.render_content(&value, &label, hidden_labels, ctx_ref, s))}
                                    </label>
                                }
                                .render_to_string();
                                Tooltip::raw_html(tooltip, item_html)
                                    .key(tooltip_key)
                                    .described_inside()
                                    .render_schema(ctx_ref, s);
                            } else {
                                s.render(view! {
                                    <label ..item_attrs>
                                        <input ..input>
                                        {Lazy::new(|s| self.render_content(&value, &label, hidden_labels, ctx_ref, s))}
                                    </label>
                                });
                            }
                        }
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
    }

    /// 合并视图没有取值时的 default：多选读 `values`，单选读 `value`。
    fn declared_values(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        if self.multiple.get(ctx) {
            return self.values.get(ctx);
        }
        self.value.iter().map(|v| v.get(ctx)).collect()
    }

    /// 布尔模式下 true/false 字面量归一成 "1"/"0"，否则被 Toggle 写过的字段选不中。
    fn normalized(&self, selected: Vec<String>) -> Vec<String> {
        if !self.boolean {
            return selected;
        }
        selected.iter().map(|v| boolean_value(v)).collect()
    }

    /// 选中态样式依赖 `input:checked + span` 这条兄弟选择器，因此文案与图标必须裹在紧跟 input 的同一个 span 里。
    fn render_content(
        &self,
        value: &str,
        label: &str,
        hidden_labels: bool,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let icon = self.icons.get(value).map(|icon| icon.get(ctx));
        sink.render(view! {
            <span>
                {icon.as_ref().map(|icon| view! {
                    <span class={ElementKind::TOGGLE_BUTTON_ICON.default_classes()} aria-hidden="true">{icon}</span>
                })}
                @if hidden_labels {
                    <span class="kxed-sr-only">{label}</span>
                } else {
                    {label}
                }
            </span>
        });
    }
}

field_builders!(ToggleButtons);
