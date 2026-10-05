use super::ClosureCtx;
use crate::{elements::ToHtml, Html};
use std::sync::Arc;

pub trait SchemaComponent: Send + Sync + 'static {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html;
}

#[derive(Clone)]
pub struct SchemaNode {
    render: Arc<dyn Fn(&ClosureCtx<'_>) -> Html + Send + Sync>,
}

impl SchemaNode {
    pub fn component(component: impl SchemaComponent) -> Self {
        Self {
            render: Arc::new(move |context| component.render_schema(context)),
        }
    }

    pub fn html(html: impl Into<Html>) -> Self {
        let html = html.into();
        Self {
            render: Arc::new(move |_| html.clone()),
        }
    }

    pub(crate) fn render(&self, context: &ClosureCtx<'_>) -> Html {
        (self.render)(context)
    }
}

impl SchemaComponent for SchemaNode {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render(context)
    }
}

#[derive(Clone, Default)]
pub struct Schema {
    nodes: Vec<SchemaNode>,
}

impl Schema {
    pub const fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        self.nodes.push(SchemaNode::component(component));
        self
    }

    pub fn components<C>(mut self, components: impl IntoIterator<Item = C>) -> Self
    where
        C: SchemaComponent,
    {
        self.nodes
            .extend(components.into_iter().map(SchemaNode::component));
        self
    }

    pub fn node(mut self, node: SchemaNode) -> Self {
        self.nodes.push(node);
        self
    }

    pub fn nodes(mut self, nodes: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.nodes.extend(nodes);
        self
    }

    pub fn html(mut self, html: impl Into<Html>) -> Self {
        self.nodes.push(SchemaNode::html(html));
        self
    }

    pub fn render(&self, context: &ClosureCtx<'_>) -> Html {
        Html::fragment(self.nodes.iter().map(|node| node.render(context)))
    }
}

impl SchemaComponent for Schema {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render(context)
    }
}

impl ToHtml for Schema {
    fn to_html(self) -> Html {
        self.render(&ClosureCtx::empty())
    }
}

#[derive(Clone)]
pub struct SchemaSource {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> Schema + Send + Sync>,
}

impl SchemaSource {
    pub fn get(&self, context: &ClosureCtx<'_>) -> Schema {
        (self.resolve)(context)
    }
}

pub trait IntoSchema {
    fn into_schema(self) -> SchemaSource;
}

impl IntoSchema for Schema {
    fn into_schema(self) -> SchemaSource {
        SchemaSource {
            resolve: Arc::new(move |_| self.clone()),
        }
    }
}

impl IntoSchema for SchemaSource {
    fn into_schema(self) -> SchemaSource {
        self
    }
}

impl<C, const N: usize> IntoSchema for [C; N]
where
    C: SchemaComponent,
{
    fn into_schema(self) -> SchemaSource {
        Schema::new().components(self).into_schema()
    }
}

impl<C> IntoSchema for Vec<C>
where
    C: SchemaComponent,
{
    fn into_schema(self) -> SchemaSource {
        Schema::new().components(self).into_schema()
    }
}

macro_rules! tuple_into_schema {
    ($(($type:ident, $value:ident)),+ $(,)?) => {
        impl<$($type),+> IntoSchema for ($($type,)+)
        where
            $($type: SchemaComponent),+
        {
            fn into_schema(self) -> SchemaSource {
                let ($($value,)+) = self;
                Schema::new()$(.component($value))+.into_schema()
            }
        }
    };
}

tuple_into_schema!((A, a));
tuple_into_schema!((A, a), (B, b));
tuple_into_schema!((A, a), (B, b), (C, c));
tuple_into_schema!((A, a), (B, b), (C, c), (D, d));
tuple_into_schema!((A, a), (B, b), (C, c), (D, d), (E, e));
tuple_into_schema!((A, a), (B, b), (C, c), (D, d), (E, e), (F, f));
tuple_into_schema!((A, a), (B, b), (C, c), (D, d), (E, e), (F, f), (G, g));
tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h)
);
tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h),
    (I, i)
);
tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h),
    (I, i),
    (J, j)
);
tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h),
    (I, i),
    (J, j),
    (K, k)
);
tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h),
    (I, i),
    (J, j),
    (K, k),
    (L, l)
);

impl<F> IntoSchema for F
where
    F: Fn(&ClosureCtx<'_>) -> Schema + Send + Sync + 'static,
{
    fn into_schema(self) -> SchemaSource {
        SchemaSource {
            resolve: Arc::new(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Label(&'static str);

    impl SchemaComponent for Label {
        fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
            Html::text(&format!("{}:{}", context.name(), self.0))
        }
    }

    #[test]
    fn schema_keeps_product_nodes_until_render() {
        let schema = Schema::new()
            .component(Label("one"))
            .component(Label("two"));
        assert_eq!(
            schema.render(&ClosureCtx::new("group", None)).__rendered(),
            "group:onegroup:two"
        );
    }
}
