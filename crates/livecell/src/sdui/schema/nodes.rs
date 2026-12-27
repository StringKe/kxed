use super::{ClosureCtx, IntoSchema};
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
    columns: Option<u8>,
}

impl Schema {
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            procedure: None,
            columns: None,
        }
    }

    /// 表单默认两列、放不下时一列；写 1 整张单列。只认资源表单、弹窗与抽屉直接渲染的那一层，嵌套 Schema 上写了无效。
    pub fn columns(mut self, columns: u8) -> Self {
        self.columns = Some(columns.max(1));
        self
    }

    /// 写在表单宿主上的 style；没声明时不写。
    pub(crate) fn columns_style(&self) -> Option<String> {
        self.columns.map(|n| format!("--kxed-form-cols:{n}"))
    }

    /// 表单绑定一个 mutation：提交与即时校验都经它，规则只写在它的 input 上，字段不写 `.rule(..)`。
    pub fn bind(procedure: impl Into<&'static str>) -> Self {
        let name = procedure.into();
        crate::sdui::record_procedure_use(name, ProcedureUsage::Form);
        let mut schema = Self::new();
        schema.procedure = Some(name);
        schema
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
            ..Self::new()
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
