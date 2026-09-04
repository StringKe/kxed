use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

pub struct TagsInput {
    pub(super) field: Field,
    values: Closure<Vec<String>>,
    separator: Closure<String>,
}

impl TagsInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TAGS_INPUT),
            values: Closure::value(Vec::new()),
            separator: Closure::value(",".to_string()),
        }
    }

    pub fn values(mut self, values: impl IntoClosure<Vec<String>>) -> Self {
        self.values = values.into_closure();
        self
    }

    pub fn tags(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.values = Closure::value(values.into_iter().map(Into::into).collect());
        self
    }

    pub fn separator(mut self, separator: impl IntoClosure<String>) -> Self {
        self.separator = separator.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let mut values = self.values.get(&ctx);
        if values.is_empty() {
            if let Some(serde_json::Value::Array(items)) = ctx.get(&prepared.name) {
                values = items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect();
            }
        }
        let separator = self.separator.get(&ctx);
        let prepared = prepared.with_state(values.join(&separator));
        let chips = values.iter().enumerate().map(|(index, value)| {
            HtmlSpan::new()
                .class(ElementKind::TAG.default_classes())
                .data("livewire-key", format!("tag:{}:{index}", prepared.name))
                .child(Html::text(value))
                .child(
                    HtmlButton::new()
                        .r#type("button")
                        .aria("label", "Remove tag")
                        .data("livewire-click", crate::FIELD_REMOVE)
                        .data(
                            "livewire-params",
                            serde_json::to_string(&[
                                serde_json::json!(prepared.name.as_str()),
                                serde_json::json!(index),
                            ])
                            .expect("tag remove params serialize"),
                        )
                        .child(Html::text("×")),
                )
                .to_html()
        });
        let input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .name(&prepared.name)
            .value(values.join(&separator))
            .data("livewire-value", "tags")
            .data("livewire-separator", separator);
        let control = HtmlDiv::new()
            .class(ElementKind::TAGS_INPUT.default_classes())
            .children(chips)
            .child(input)
            .to_html();
        prepared.wrap(control, FieldChrome::Group, None)
    }
}

field_builders!(TagsInput);
