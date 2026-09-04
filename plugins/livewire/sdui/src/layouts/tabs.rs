use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlButton, HtmlDiv, ToHtml};

pub struct Tab {
    label: Closure<String>,
    schema: SchemaSource,
    disabled: Closure<bool>,
}

impl Tab {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            schema: Schema::new().into_schema(),
            disabled: Closure::value(false),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

pub struct Tabs {
    name: Closure<String>,
    tabs: Vec<Tab>,
    active: Closure<usize>,
    assets: Assets,
}

impl Tabs {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            tabs: Vec::new(),
            active: Closure::value(0),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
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
        let name = token(&self.name.get(context));
        let active = self
            .active
            .get(context)
            .min(self.tabs.len().saturating_sub(1));
        let mut buttons = Vec::with_capacity(self.tabs.len());
        let mut panels = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            let tab_id = format!("{name}-tab-{index}");
            let panel_id = format!("{name}-panel-{index}");
            let disabled = tab.disabled.get(context);
            let selected = active == index;
            let mut button = HtmlButton::new()
                .id(&tab_id)
                .class(ElementKind::TAB.default_classes())
                .r#type("button")
                .role("tab")
                .aria("selected", selected.to_string())
                .tabindex(if selected { 0 } else { -1 })
                .attr("x-bind:aria-selected", format!("active === {index}"))
                .attr("x-bind:tabindex", format!("active === {index} ? 0 : -1"))
                .aria("controls", &panel_id)
                .child(Html::text(&tab.label.get(context)));
            if disabled {
                button = button.disabled();
            } else {
                button = button.attr("x-on:click", format!("active = {index}"));
            }
            buttons.push(button.to_html());
            panels.push(
                HtmlDiv::new()
                    .id(&panel_id)
                    .class(ElementKind::TAB_PANEL.default_classes())
                    .role("tabpanel")
                    .aria("labelledby", &tab_id)
                    .attr("x-cloak", "")
                    .attr("x-show", format!("active === {index}"))
                    .child(tab.schema.get(context).render(context))
                    .to_html(),
            );
        }
        HtmlDiv::new()
            .class(ElementKind::TABS.default_classes())
            .attr("x-data", format!("{{active:{active}}}"))
            .child(
                HtmlDiv::new()
                    .class(ElementKind::TAB_LIST.default_classes())
                    .role("tablist")
                    .children(buttons),
            )
            .children(panels)
            .to_html()
            .with_assets(&self.assets)
    }
}

fn token(value: &str) -> String {
    let token: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if token.is_empty() {
        "tabs".to_string()
    } else {
        token
    }
}
