use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlDiv, ToHtml};

pub struct Group {
    schema: SchemaSource,
    visible: Closure<bool>,
    assets: Assets,
}

impl Group {
    pub fn make() -> Self {
        Self {
            schema: Schema::new().into_schema(),
            visible: Closure::value(true),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        if !self.visible.get(context) {
            return Html::default();
        }
        HtmlDiv::new()
            .class(ElementKind::Group.default_classes())
            .child(self.schema.get(context).render(context))
            .to_html()
            .with_assets(&self.assets)
    }
}

impl Default for Group {
    fn default() -> Self {
        Self::make()
    }
}
