use super::ClosureCtx;
use crate::sdui::{ProcedureUsage, RenderSink, RenderSsr, render_to_string, render_with_assets};
use std::sync::Arc;

pub trait SchemaComponent: Send + Sync + 'static {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>);

    /// 声明本组件渲染所需读取的记录字段路径（支持点分路径），详情页默认投影会自动收集并保留这些字段。
    fn projected_fields(&self) -> Vec<String> {
        Vec::new()
    }
}

pub trait SchemaComponentExt: SchemaComponent {
    /// 在父视图中组合借用的组件，沿用当前字段状态、校验和语言。
    fn view_in(&self, ctx: &ClosureCtx<'_>) -> impl RenderSsr
    where
        Self: Sized,
    {
        crate::Lazy::new(move |sink| self.render_schema(ctx, sink))
    }

    fn render_schema_to_string(&self, ctx: &ClosureCtx<'_>) -> String {
        render_to_string(|sink| self.render_schema(ctx, sink))
    }

    fn render_schema_with_assets(&self, ctx: &ClosureCtx<'_>) -> (String, kxed_view::Assets) {
        render_with_assets(|sink| self.render_schema(ctx, sink))
    }
}

impl<T: SchemaComponent + ?Sized> SchemaComponentExt for T {}

type SchemaNodeRenderFn = Arc<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

#[derive(Clone)]
pub struct SchemaNode {
    render: SchemaNodeRenderFn,
}

impl SchemaNode {
    pub fn component(component: impl SchemaComponent) -> Self {
        Self {
            render: Arc::new(move |ctx, sink| {
                crate::sdui::infolist::record_component_fields(&component);
                component.render_schema(ctx, sink);
            }),
        }
    }

    pub fn raw_html(html: impl Into<String>) -> Self {
        let html = html.into();
        Self {
            render: Arc::new(move |_, sink| sink.buf.push_raw(&html)),
        }
    }

    pub fn view<V: RenderSsr + Send + Sync + 'static>(view: V) -> Self {
        Self {
            render: Arc::new(move |_, sink| view.render_to(sink)),
        }
    }

    pub fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        (self.render)(ctx, sink);
    }
}

impl SchemaComponent for SchemaNode {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render(ctx, sink);
    }
}

#[derive(Clone, Default)]
pub struct Schema {
    nodes: Vec<SchemaNode>,
    procedure: Option<&'static str>,
}

impl Schema {
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            procedure: None,
        }
    }

    /// 表单绑定一个 mutation：提交与即时校验都经它，规则只写在它的 input 上，字段不写 `.rule(..)`。
    pub fn bind(procedure: impl Into<&'static str>) -> Self {
        let name = procedure.into();
        crate::sdui::record_procedure_use(name, ProcedureUsage::Form);
        Self {
            nodes: Vec::new(),
            procedure: Some(name),
        }
    }

    pub fn procedure(&self) -> Option<&'static str> {
        self.procedure
    }

    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        let from = self.nodes.len();
        self.nodes.push(SchemaNode::component(component));
        self.unruled(from)
    }

    pub fn components<C>(mut self, components: impl IntoIterator<Item = C>) -> Self
    where
        C: SchemaComponent,
    {
        let from = self.nodes.len();
        self.nodes
            .extend(components.into_iter().map(SchemaNode::component));
        self.unruled(from)
    }

    pub fn node(mut self, node: SchemaNode) -> Self {
        let from = self.nodes.len();
        self.nodes.push(node);
        self.unruled(from)
    }

    pub fn nodes(mut self, nodes: impl IntoIterator<Item = SchemaNode>) -> Self {
        let from = self.nodes.len();
        self.nodes.extend(nodes);
        self.unruled(from)
    }

    /// 绑定 procedure 的表单只按 input 上的 garde 校验，字段再写 `.rule(..)` 是两份规则，在构造表单时就失败。
    fn unruled(self, from: usize) -> Self {
        let Some(name) = self.procedure else {
            return self;
        };
        let added = Self {
            nodes: self.nodes[from..].to_vec(),
            procedure: None,
        };
        if super::Validator::from_schema(added).has_rules() {
            panic!(
                "the form bound to `{name}` declares .rule(..); validation rules belong to the procedure input"
            );
        }
        self
    }

    /// 各字段 `remote(query)` 用到的 query 名字，按字段顺序，启动核对用。
    pub fn options_procedures(&self) -> Vec<&'static str> {
        let mut fields = super::derived::FieldSet::default();
        fields.source(self.clone().into_schema());
        fields
            .entries(&ClosureCtx::empty())
            .into_iter()
            .filter_map(|entry| entry.field.options_procedure)
            .collect()
    }

    /// `bind` 的 mutation 加各字段 `remote` 的 query。页面里的 `bind` 与 `remote` 注册时已自动登记，这份清单给 Resource 的表单与只在 mount 之后才构造的表单手写 `procedure_uses()` 用。
    pub fn procedure_uses(&self) -> Vec<(&'static str, ProcedureUsage)> {
        let options = self.options_procedures().into_iter();
        self.procedure
            .map(|name| (name, ProcedureUsage::Form))
            .into_iter()
            .chain(options.map(|name| (name, ProcedureUsage::Options)))
            .collect()
    }

    pub fn raw_html(mut self, html: impl Into<String>) -> Self {
        self.nodes.push(SchemaNode::raw_html(html));
        self
    }

    pub fn view<V: RenderSsr + Send + Sync + 'static>(mut self, view: V) -> Self {
        self.nodes.push(SchemaNode::view(view));
        self
    }

    pub fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !super::nested::collecting(ctx) && !ctx.defaults_merged() && !self.nodes.is_empty() {
            let (merged, _) = super::derived::resolve_defaults(ctx.schema_state(), ctx, |c| {
                super::derived::collect_nodes_defaults(&self.nodes, c)
            });
            if let Some(merged) = merged {
                let effective = ctx.with_schema_state(&merged).with_defaults_merged();
                for node in &self.nodes {
                    node.render(&effective, sink);
                }
                return;
            }
            let marked = ctx.with_defaults_merged();
            for node in &self.nodes {
                node.render(&marked, sink);
            }
            return;
        }
        for node in &self.nodes {
            node.render(ctx, sink);
        }
    }

    pub fn render_to_string(&self, ctx: &ClosureCtx<'_>) -> String {
        render_to_string(|sink| self.render(ctx, sink))
    }
}

impl SchemaComponent for Schema {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render(ctx, sink);
    }
}

impl RenderSsr for Schema {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render(&ClosureCtx::empty(), sink);
    }
}

#[derive(Clone)]
pub struct SchemaSource {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> Schema + Send + Sync>,
}

impl SchemaSource {
    pub fn view_in<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        crate::Lazy::new(move |sink| self.get(ctx).render(ctx, sink))
    }

    pub fn get(&self, ctx: &ClosureCtx<'_>) -> Schema {
        (self.resolve)(ctx)
    }
}

impl SchemaComponent for SchemaSource {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.get(ctx).render(ctx, sink);
    }
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` 无法转换为 `SchemaSource`（未实现 `IntoSchema`）",
    label = "传入 `Schema`、`Vec<SchemaNode>` 或闭包 `|ctx: &ClosureCtx<'_>| -> Schema`",
    note = "表单/详情容器的子节点可使用 `Schema::new().component(...)` 或动态返回 `Schema` 的闭包"
)]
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
    (($type:ident, $value:ident)) => {
        impl<$type: SchemaComponent> IntoSchema for ($type,) {
            fn into_schema(self) -> SchemaSource {
                Schema::new().component(self.0).into_schema()
            }
        }
    };
    (($first_t:ident, $first_v:ident), $(($type:ident, $value:ident)),+) => {
        tuple_into_schema!($(($type, $value)),+);
        impl<$first_t, $($type),+> IntoSchema for ($first_t, $($type),+)
        where
            $first_t: SchemaComponent,
            $($type: SchemaComponent),+
        {
            fn into_schema(self) -> SchemaSource {
                let ($first_v, $($value),+) = self;
                Schema::new().component($first_v)$(.component($value))+.into_schema()
            }
        }
    };
}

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
        fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_escaped(&format!("{}:{}", ctx.name(), self.0));
        }
    }
    #[test]
    fn schema_keeps_product_nodes_until_render() {
        let schema = Schema::new()
            .component(Label("one"))
            .component(Label("two"));
        assert_eq!(
            schema.render_to_string(&ClosureCtx::new("group", None)),
            "group:onegroup:two"
        );
    }
}
