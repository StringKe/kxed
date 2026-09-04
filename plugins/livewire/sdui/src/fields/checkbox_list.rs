use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, ToHtml};

pub struct CheckboxOption {
    value: Closure<String>,
    label: Closure<String>,
    disabled: Closure<bool>,
}

impl CheckboxOption {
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

pub struct CheckboxList {
    pub(super) field: Field,
    values: Vec<Closure<String>>,
    options: Vec<CheckboxOption>,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
}

impl CheckboxList {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::CHECKBOX_LIST),
            values: Vec::new(),
            options: Vec::new(),
            searchable: Closure::value(false),
            search_placeholder: Closure::value("Search".to_string()),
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let values: Vec<String> = self.values.iter().map(|value| value.get(&ctx)).collect();
        let prepared = prepared.with_state(values.join(","));
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let mut options = Vec::new();
        for (index, option) in self.options.iter().enumerate() {
            let id = format!("{}-{index}", prepared.name);
            let value = option.value.get(&ctx);
            let label = option.label.get(&ctx);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.control_attributes())
                .data("livewire-value", "array")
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
            let mut option = HtmlLabel::new()
                .r#for(id)
                .data("livewire-key", format!("option:{}:{value}", prepared.name))
                .child(input)
                .child(Html::text(&label));
            if searchable {
                let label =
                    serde_json::to_string(&label).expect("checkbox option label serializes");
                option = option.attr(
                    "x-show",
                    format!(
                        "search === '' || {label}.toLowerCase().includes(search.toLowerCase())"
                    ),
                );
            }
            options.push(option.to_html());
        }
        let mut group = HtmlDiv::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if prepared.is_inline() {
            group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        if searchable {
            group = group.attr("x-data", "{search:''}").child(
                HtmlInput::new()
                    .class(ElementKind::OPTIONS_SEARCH.default_classes())
                    .r#type("search")
                    .placeholder(self.search_placeholder.get(&ctx))
                    .attr("x-model", "search"),
            );
        }
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

field_builders!(CheckboxList);
