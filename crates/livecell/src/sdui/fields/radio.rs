use super::choice::{
    apply_grid, boolean_value, choice_style, GridDirection, OptionGrid, OptionText, FALSE_VALUE,
    TRUE_VALUE,
};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlLabel, ToHtml};

pub struct RadioOption {
    value: Closure<String>,
    label: Closure<String>,
    description: Option<Closure<String>>,
    disabled: Closure<bool>,
}

impl RadioOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            description: None,
            disabled: Closure::value(false),
        }
    }

    /// 选项的副标题，排在标签下面，与标签同属一个 `<label>` 因此点击区域不变。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    fn description_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.description
            .as_ref()
            .map(|description| description.get(ctx))
            .filter(|text| !text.is_empty())
    }
}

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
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
        let ctx = prepared.ctx();
        let mut options = Vec::with_capacity(self.options.len());
        for (index, option) in self.options.iter().enumerate() {
            let id = format!("{}-{index}", prepared.name);
            let value = option.value.get(&ctx);
            let label = option.label.get(&ctx);
            let description = option.description_text(&ctx);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Radio))
                .id(&id)
                .r#type("radio")
                .name(&prepared.name)
                .class(ElementKind::RADIO.default_classes())
                .value(&value);
            if self.boolean {
                input = input.data("livecell-value", "boolean");
            }
            if selected == value {
                input = input.checked();
            }
            if option.disabled.get(&ctx) {
                input = input.disabled();
            }
            let text = OptionText::plain(&label).describe(description.as_deref());
            let mut item = HtmlLabel::new()
                .r#for(id)
                .data("livecell-key", format!("option:{}:{value}", prepared.name))
                .child(input)
                .child(text.render());
            if text.is_stacked() {
                item = item.class(ElementKind::OPTION_STACKED.default_classes());
            }
            options.push(item.to_html());
        }
        let mut group = HtmlDiv::new()
            .class(ElementKind::RADIO_GROUP.default_classes())
            .role("radiogroup");
        if prepared.is_inline() {
            group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        group = apply_grid(group, &self.grid, &ctx, self.options.len(), 0);
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

field_builders!(Radio);
