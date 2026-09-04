use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlButton, HtmlDiv, ToHtml};

pub struct Step {
    label: Closure<String>,
    schema: SchemaSource,
}

impl Step {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            schema: Schema::new().into_schema(),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

pub struct Wizard {
    name: Closure<String>,
    steps: Vec<Step>,
    active: Closure<usize>,
    assets: Assets,
}

impl Wizard {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            steps: Vec::new(),
            active: Closure::value(0),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn steps(mut self, steps: impl IntoIterator<Item = Step>) -> Self {
        self.steps.extend(steps);
        self
    }

    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let name = self.name.get(context);
        let stored = context
            .get(&name)
            .and_then(serde_json::Value::as_u64)
            .map(|value| value as usize);
        let last = self.steps.len().saturating_sub(1);
        let active = stored.unwrap_or_else(|| self.active.get(context)).min(last);
        let mut list = HtmlDiv::new()
            .class(ElementKind::WIZARD_LIST.default_classes())
            .role("tablist");
        let mut panels = Vec::with_capacity(self.steps.len());
        for (index, step) in self.steps.iter().enumerate() {
            list = list.child(
                HtmlButton::new()
                    .r#type("button")
                    .role("tab")
                    .aria("selected", (active == index).to_string())
                    .data("livewire-click", crate::FIELD_SELECT)
                    .data(
                        "livewire-params",
                        serde_json::to_string(&[
                            serde_json::json!(name.as_str()),
                            serde_json::json!(index),
                        ])
                        .expect("wizard step params serialize"),
                    )
                    .child(Html::text(&step.label.get(context))),
            );
            if index == active {
                panels.push(
                    HtmlDiv::new()
                        .class(ElementKind::WIZARD_PANEL.default_classes())
                        .role("tabpanel")
                        .data("livewire-key", format!("wizard:{name}:{index}"))
                        .child(step.schema.get(context).render(context))
                        .to_html(),
                );
            }
        }
        let mut actions = HtmlDiv::new();
        if active > 0 {
            actions = actions.child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livewire-click", crate::FIELD_PREV)
                    .data(
                        "livewire-params",
                        serde_json::to_string(&[name.as_str()])
                            .expect("wizard prev params serialize"),
                    )
                    .child(Html::text("Back")),
            );
        }
        if active < last {
            actions = actions.child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livewire-click", crate::FIELD_NEXT)
                    .data(
                        "livewire-params",
                        serde_json::to_string(&[name.as_str()])
                            .expect("wizard next params serialize"),
                    )
                    .child(Html::text("Next")),
            );
        }
        HtmlDiv::new()
            .class(ElementKind::WIZARD.default_classes())
            .data("livewire-wizard", &name)
            .child(list)
            .children(panels)
            .child(actions)
            .to_html()
            .with_assets(&self.assets)
    }
}
