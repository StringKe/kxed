use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, IntoClosure, IntoSchema, Schema,
    SchemaSource,
};
use crate::{Assets, Button, Html, HtmlDiv, HtmlH2, HtmlP, ToHtml};

pub struct Modal {
    heading: Closure<String>,
    description: Option<Closure<String>>,
    schema: SchemaSource,
    submit_label: Closure<String>,
    cancel_label: Closure<String>,
    close_on_escape: Closure<bool>,
    assets: Assets,
}

impl Modal {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            heading: heading.into_closure(),
            description: None,
            schema: Schema::new().into_schema(),
            submit_label: Closure::value("Confirm".to_string()),
            cancel_label: Closure::value("Cancel".to_string()),
            close_on_escape: Closure::value(true),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn submit_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.submit_label = label.into_closure();
        self
    }

    pub fn cancel_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.cancel_label = label.into_closure();
        self
    }

    pub fn close_on_escape(mut self, close: impl IntoClosure<bool>) -> Self {
        self.close_on_escape = close.into_closure();
        self
    }

    pub(crate) fn render_with_context(
        &self,
        context: &ClosureCtx<'_>,
        action: &str,
        arguments: Vec<serde_json::Value>,
        metadata: serde_json::Value,
    ) -> Html {
        let action_json = serde_json::to_string(action).expect("action name serializes");
        let heading = self.heading.get(context);
        let heading_id = format!("kxed-modal-{}-heading", safe_token(action));
        let mut panel = HtmlDiv::new()
            .class("kxed-modal-panel")
            .role("dialog")
            .aria("modal", "true")
            .aria("labelledby", &heading_id)
            .child(
                HtmlH2::new()
                    .id(&heading_id)
                    .class("kxed-modal-heading")
                    .child(Html::text(&heading)),
            );
        if let Some(description) = &self.description {
            panel = panel.child(
                HtmlP::new()
                    .class("kxed-modal-description")
                    .child(Html::text(&description.get(context))),
            );
        }
        panel = panel.child(
            HtmlDiv::new()
                .class("kxed-modal-body")
                .child(self.schema.get(context).render(context)),
        );
        let cancel = Button::make(self.cancel_label.get(context))
            .color(crate::Color::Gray)
            .outlined()
            .alpine("x-on:click", "open=false");
        let submit = Button::make(self.submit_label.get(context))
            .action(action.to_string())
            .arguments(arguments)
            .metadata(metadata);
        panel = panel.child(
            HtmlDiv::new()
                .class("kxed-modal-actions")
                .child(cancel.render_with_context(context))
                .child(submit.render_with_context(context)),
        );
        let mut modal = HtmlDiv::new()
            .class("kxed-modal")
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr(
                "x-on:kxed:message-completed.dot.window",
                format!("if ($event.detail.target === {action_json}) open=false"),
            )
            .child(
                HtmlDiv::new()
                    .class("kxed-modal-backdrop")
                    .attr("x-on:click", "open=false"),
            )
            .child(panel);
        if self.close_on_escape.get(context) {
            modal = modal.attr("x-on:keydown.escape.window", "open=false");
        }
        modal.to_html().with_assets(&self.assets)
    }
}

fn safe_token(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect()
}
