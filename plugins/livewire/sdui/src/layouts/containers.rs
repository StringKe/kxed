use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlDiv, HtmlFieldset, HtmlH2, HtmlLegend, HtmlP, HtmlSection, ToHtml};

pub struct Section {
    heading: Closure<String>,
    description: Option<Closure<String>>,
    collapsed: Closure<bool>,
    collapsible: Closure<bool>,
    schema: SchemaSource,
    children: Vec<Html>,
    assets: Assets,
}

impl Section {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            heading: heading.into_closure(),
            description: None,
            collapsed: Closure::value(false),
            collapsible: Closure::value(false),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut header = HtmlDiv::new()
            .class(ElementKind::SECTION_HEADER.default_classes())
            .child(HtmlH2::new().child(Html::text(&self.heading.get(ctx))));
        if let Some(description) = &self.description {
            header = header.child(
                HtmlP::new()
                    .class(ElementKind::SECTION_DESCRIPTION.default_classes())
                    .child(Html::text(&description.get(ctx))),
            );
        }
        let body = HtmlDiv::new()
            .class(ElementKind::SECTION_BODY.default_classes())
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone());
        let mut section = HtmlSection::new().class(ElementKind::SECTION.default_classes());
        let collapsed = self.collapsed.get(ctx);
        if self.collapsible.get(ctx) || collapsed {
            let open = if collapsed { "false" } else { "true" };
            section = section
                .attr("x-data", format!("{{open:{open}}}"))
                .child(header.attr("x-on:click", "open=!open"))
                .child(body.attr("x-show", "open"));
        } else {
            section = section.child(header).child(body);
        }
        section.to_html().with_assets(&self.assets)
    }
}

pub struct Fieldset {
    legend: Closure<String>,
    schema: SchemaSource,
    children: Vec<Html>,
    assets: Assets,
}

impl Fieldset {
    pub fn make(legend: impl IntoClosure<String>) -> Self {
        Self {
            legend: legend.into_closure(),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        HtmlFieldset::new()
            .class(ElementKind::FIELDSET.default_classes())
            .child(HtmlLegend::new().child(Html::text(&self.legend.get(ctx))))
            .child(
                HtmlDiv::new()
                    .class(ElementKind::FIELDSET_BODY.default_classes())
                    .child(self.schema.get(ctx).render(ctx))
                    .children(self.children.clone()),
            )
            .to_html()
            .with_assets(&self.assets)
    }
}

pub struct Grid {
    columns: Closure<u8>,
    schema: SchemaSource,
    children: Vec<Html>,
    assets: Assets,
}

impl Grid {
    pub fn make(columns: impl IntoClosure<u8>) -> Self {
        Self {
            columns: columns.into_closure(),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let columns = self.columns.get(ctx).max(1);
        HtmlDiv::new()
            .class(ElementKind::GRID.default_classes())
            .attr("style", format!("--kxed-cols:{columns}"))
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone())
            .to_html()
            .with_assets(&self.assets)
    }
}
