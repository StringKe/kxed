use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, ToHtml};

pub struct RadioOption {
    value: Closure<String>,
    label: Closure<String>,
    disabled: Closure<bool>,
}

impl RadioOption {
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

pub struct Radio {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    options: Vec<RadioOption>,
}

impl Radio {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::RADIO),
            value: None,
            options: Vec::new(),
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

    pub fn boolean(self) -> Self {
        self.options([RadioOption::new("1", "Yes"), RadioOption::new("0", "No")])
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = match &self.value {
            Some(value) => self.field.bind(value, context),
            None => self.field.bind(&Closure::value(String::new()), context),
        };
        let ctx = prepared.ctx();
        let mut options = Vec::new();
        for (index, option) in self.options.iter().enumerate() {
            let id = format!("{}-{index}", prepared.name);
            let value = option.value.get(&ctx);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.control_attributes())
                .id(&id)
                .r#type("radio")
                .name(&prepared.name)
                .class(ElementKind::RADIO.default_classes())
                .value(&value);
            if selected == value {
                input = input.checked();
            }
            if option.disabled.get(&ctx) {
                input = input.disabled();
            }
            options.push(
                HtmlLabel::new()
                    .r#for(id)
                    .data("livewire-key", format!("option:{}:{value}", prepared.name))
                    .child(input)
                    .child(Html::text(&option.label.get(&ctx)))
                    .to_html(),
            );
        }
        let mut group = HtmlDiv::new()
            .class(ElementKind::RADIO_GROUP.default_classes())
            .role("radiogroup");
        if prepared.is_inline() {
            group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

field_builders!(Radio);
