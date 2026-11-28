use super::choice::{apply_grid, choice_style, GridDirection, OptionGrid, OptionText};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlLabel, ToHtml};

pub struct CheckboxOption {
    value: Closure<String>,
    label: Closure<String>,
    description: Option<Closure<String>>,
    disabled: Closure<bool>,
}

impl CheckboxOption {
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

pub struct CheckboxList {
    pub(super) field: Field,
    values: Vec<Closure<String>>,
    options: Vec<CheckboxOption>,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
    grid: OptionGrid,
}

impl CheckboxList {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::CHECKBOX_LIST);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            values: Vec::new(),
            options: Vec::new(),
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            grid: OptionGrid::default(),
        }
    }

    pub fn values(mut self, values: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.values = values.into_iter().map(IntoClosure::into_closure).collect();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = CheckboxOption>) -> Self {
        self.options.extend(options);
        self
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, values) = self.field.bind_values(ctx, |ctx| {
            self.values.iter().map(|value| value.get(ctx)).collect()
        });
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let mut options = Vec::with_capacity(self.options.len());
        for (index, option) in self.options.iter().enumerate() {
            let id = format!("{}-{index}", prepared.name);
            let value = option.value.get(&ctx);
            let label = option.label.get(&ctx);
            let description = option.description_text(&ctx);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Checkbox))
                .data("livecell-value", "array")
                .id(&id)
                .r#type("checkbox")
                .name(&prepared.name)
                .class(ElementKind::CHECKBOX.default_classes())
                .value(&value);
            if values.iter().any(|selected| selected == &value) {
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
            if searchable {
                item = item.attr("x-show", show_expression(&label));
            }
            options.push(item.to_html());
        }
        prepared.register_options(self.options.iter().map(|option| option.value.get(&ctx)));
        let mut group = HtmlDiv::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if prepared.is_inline() {
            group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        // 搜索框独占整行，因此列填充时要多留一行给它，否则最后一列会溢出栅格。
        group = apply_grid(
            group,
            &self.grid,
            &ctx,
            self.options.len(),
            usize::from(searchable),
        );
        if searchable {
            group = group.attr("x-data", "{search:''}").child(
                HtmlInput::new()
                    .class(ElementKind::OPTIONS_SEARCH.default_classes())
                    .r#type("search")
                    .placeholder(self.search_placeholder.get(&ctx))
                    .aria("label", prepared.search_label())
                    .attr("x-model", "search"),
            );
        }
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

/// 本地过滤：搜索词为空时全部显示，否则按标签做大小写无关的子串匹配。
fn show_expression(label: &str) -> String {
    let label = serde_json::to_string(label).expect("checkbox option label serializes");
    format!("search === '' || {label}.toLowerCase().includes(search.toLowerCase())")
}

field_builders!(CheckboxList);
