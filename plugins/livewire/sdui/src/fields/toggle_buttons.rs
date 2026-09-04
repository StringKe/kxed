use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, ToHtml};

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
}

impl ToggleButtons {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TOGGLE_BUTTONS),
            value: None,
            values: Closure::value(Vec::new()),
            options: Vec::new(),
            multiple: Closure::value(false),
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
        self.options.extend(options);
        self
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.multiple = multiple.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let multiple = self.multiple.get(&ctx);
        let selected = if multiple {
            self.values.get(&ctx)
        } else {
            self.value
                .as_ref()
                .map(|value| vec![value.get(&ctx)])
                .unwrap_or_default()
        };
        let prepared = prepared.with_state(selected.join(","));
        let ctx = prepared.ctx();
        let mut options = Vec::with_capacity(self.options.len());
        for (index, option) in self.options.iter().enumerate() {
            let value = option.value.get(&ctx);
            let id = format!("{}-{index}", prepared.name);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.control_attributes())
                .id(&id)
                .r#type(if multiple { "checkbox" } else { "radio" })
                .name(&prepared.name)
                .value(&value);
            if multiple {
                input = input.data("livewire-value", "array");
            }
            if selected.iter().any(|selected| selected == &value) {
                input = input.checked();
            }
            if option.disabled.get(&ctx) {
                input = input.disabled();
            }
            options.push(
                HtmlLabel::new()
                    .class(ElementKind::TOGGLE_BUTTON.default_classes())
                    .r#for(id)
                    .data("livewire-key", format!("option:{}:{value}", prepared.name))
                    .child(input)
                    .child(HtmlSpan::new().child(Html::text(&option.label.get(&ctx))))
                    .to_html(),
            );
        }
        prepared.wrap(
            HtmlDiv::new()
                .class(ElementKind::TOGGLE_BUTTONS.default_classes())
                .children(options)
                .to_html(),
            FieldChrome::Group,
            None,
        )
    }
}

field_builders!(ToggleButtons);
