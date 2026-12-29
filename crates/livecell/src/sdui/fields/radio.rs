use super::choice::{
    FALSE_VALUE, GridDirection, OptionGrid, OptionText, TRUE_VALUE, apply_grid, boolean_value,
    choice_style, define_choice_option, option_input_attributes, required_group,
};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, view};

define_choice_option!(RadioOption);

pub struct Radio {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    options: Vec<RadioOption>,
    grid: OptionGrid,
    boolean: bool,
}

impl Radio {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::RADIO);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            value: None,
            options: Vec::new(),
            grid: OptionGrid::default(),
            boolean: false,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = RadioOption>) -> Self {
        let options: Vec<_> = options.into_iter().collect();
        self.field
            .label_options(options.iter().map(|option| (&option.value, &option.label)));
        self.options.extend(options);
        self
    }

    /// 选项分成几列排布。列数缺省时保持单列，输出不带任何栅格属性。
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

    /// 自定义真假两项文案的布尔单选。取值固定是 "1" 与 "0"，`Field::bind_bool` 把它们与 true/false 归一到同一组真值，因此与 Toggle、Checkbox 互通。
    pub fn boolean_labels(
        mut self,
        true_label: impl IntoClosure<String>,
        false_label: impl IntoClosure<String>,
    ) -> Self {
        self.boolean = true;
        self.options([
            RadioOption::new(TRUE_VALUE, true_label),
            RadioOption::new(FALSE_VALUE, false_label),
        ])
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, bound) = match &self.value {
            Some(value) => self.field.bind(value, ctx),
            None => self.field.bind(&Closure::value(String::new()), ctx),
        };
        // 布尔单选走的是文本取值路径，store 里的 true/false 字面量要先归一成 "1"/"0"，否则与选项值比不上，被 Toggle 写过的字段就选不中。
        let selected = if self.boolean {
            boolean_value(&bound)
        } else {
            bound
        };
        let (group, items) = {
            let ctx = prepared.ctx();
            let base_attrs = option_input_attributes(&prepared, false);
            let mut group = prepared
                .labelled(AttrBag::new())
                .class(ElementKind::RADIO_GROUP.default_classes());
            if prepared.is_inline() {
                group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
            }
            group = apply_grid(group, &self.grid, &ctx, self.options.len(), 0);
            let (group, _) = required_group(&prepared, group, false);
            let items: Vec<(String, AttrBag, AttrBag, String, Option<String>)> = self
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    let id = format!("{}-{index}", prepared.name);
                    let value = option.value.get(&ctx);
                    let label = option.label.get(&ctx);
                    let description = option.description_text(&ctx);
                    let mut input = base_attrs
                        .clone()
                        .id(&id)
                        .attr("type", "radio")
                        .name(&prepared.name)
                        .attr("value", &value);
                    if self.boolean {
                        input = input.data("livecell-value", "boolean");
                    }
                    if selected == value {
                        input = input.boolean("checked", true);
                    }
                    if option.disabled.get(&ctx) {
                        input = input.boolean("disabled", true);
                    }
                    let text = OptionText::plain(&label).describe(description.as_deref());
                    let key = format!("option:{}:{value}", prepared.name);
                    let mut item = AttrBag::new().attr("for", &id).data("livecell-key", &key);
                    if text.is_stacked() {
                        item = item.class(ElementKind::OPTION_STACKED.default_classes());
                    }
                    (key, item, input, label, description)
                })
                .collect();
            (group, items)
        };
        prepared.wrap(
            view! {
                <div ..group>
                    @for (key, item, input, label, description) in &items key=key.as_str() {
                        <label ..item>
                            <input ..input>
                            {OptionText::plain(label).describe(description.as_deref()).view()}
                        </label>
                    }
                </div>
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

field_builders!(Radio);
