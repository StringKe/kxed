//! Split 布局：一行里若干列，每列可配宽度权重。列收任意 `SchemaComponent`，也收单个 entry，因此表单字段、只读 entry 与自定义组件能排在同一行。

use super::render::render_entry;
use super::InfolistEntry;
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::{
    field_api::component_asset_builders, shape, Closure, ClosureCtx, ColumnSpan, ElementKind,
    SchemaComponent, SchemaNode, Surface,
};
use crate::sdui::{push_assets, push_style, Assets, RenderSink, RenderSsr};

/// 单列权重上限。权重只是栅格里的跨列数，再大的数只会在窄容器里挤出隐式列。
const MAX_WEIGHT: u16 = 12;

struct SplitColumn {
    weight: u16,
    node: SchemaNode,
}

impl SplitColumn {
    fn render_cell(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let span = ColumnSpan {
            medium: Some(Closure::value(self.weight)),
            ..ColumnSpan::default()
        };
        let _shape = shape::open(ctx, shape::Block::Grid, &GridColumns::default(), &span);
        self.node.render_schema(ctx, sink);
    }
}

/// 一行里的若干列。默认跟随主题的自适应栅格：容器窄到放不下时自动折成更少的列；`no_wrap` 改成按权重总数的固定栅格，所有列始终留在同一行。
pub struct Split {
    columns: Vec<SplitColumn>,
    wrap: bool,
    assets: Assets,
}

impl Split {
    pub fn make() -> Self {
        Self {
            columns: Vec::new(),
            wrap: true,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 追加一列，权重 1。
    pub fn component(self, component: impl SchemaComponent) -> Self {
        self.weighted(1, component)
    }

    /// 追加一列并指定宽度权重：权重 2 的列占两格栅格，权重 1 的占一格。
    pub fn weighted(mut self, weight: u16, component: impl SchemaComponent) -> Self {
        self.columns.push(SplitColumn {
            weight: weight.clamp(1, MAX_WEIGHT),
            node: SchemaNode::component(component),
        });
        self
    }

    /// 每个组件各占一列。
    pub fn components<C>(mut self, components: impl IntoIterator<Item = C>) -> Self
    where
        C: SchemaComponent,
    {
        for component in components {
            self = self.component(component);
        }
        self
    }

    /// 追加一列 entry，自带 `<dl>` 外壳。
    pub fn entry(self, entry: impl InfolistEntry) -> Self {
        self.weighted_entry(1, entry)
    }

    pub fn weighted_entry(self, weight: u16, entry: impl InfolistEntry) -> Self {
        self.weighted(weight, EntryColumn(Box::new(entry)))
    }

    pub fn entries<E>(mut self, entries: impl IntoIterator<Item = E>) -> Self
    where
        E: InfolistEntry,
    {
        for entry in entries {
            self = self.entry(entry);
        }
        self
    }

    pub fn raw_html(mut self, html: impl Into<String>) -> Self {
        self.columns.push(SplitColumn {
            weight: 1,
            node: SchemaNode::raw_html(html),
        });
        self
    }

    pub fn view<V: RenderSsr + Send + Sync + 'static>(mut self, view: V) -> Self {
        self.columns.push(SplitColumn {
            weight: 1,
            node: SchemaNode::view(view),
        });
        self
    }

    /// 关掉折行：栅格改成权重总数那么多等分列，每列按权重跨格，窄屏也不换行。
    pub fn no_wrap(mut self) -> Self {
        self.wrap = false;
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let total = self
            .columns
            .iter()
            .map(|column| column.weight)
            .sum::<u16>()
            .max(1);
        let columns = GridColumns {
            medium: Some(Closure::value(u8::try_from(total).unwrap_or(u8::MAX))),
            ..GridColumns::default()
        };
        let _shape = shape::open(ctx, shape::Block::Grid, &columns, &ColumnSpan::default());
        let class = ElementKind::INFOLIST_SPLIT.default_classes();
        let style = if self.wrap {
            format!("--kxed-cols-md:{total}")
        } else {
            format!("grid-template-columns:repeat({total},minmax(0,1fr))")
        };
        sink.render(crate::view! {
            <div class={class} style={&style}>
                @for (idx, column) in self.columns.iter().enumerate() key=idx {
                    <div style={self.column_style(column.weight)}>
                        {crate::Lazy::new(move |s: &mut RenderSink<'_>| {
                            column.render_cell(ctx, s);
                        })}
                    </div>
                }
            </div>
        });
        push_assets(sink, &self.assets);
        push_style(sink, crate::sdui::style!(file: "assets/split.css"));
    }

    /// 折行时权重只在 md 断点起生效，更窄时每列独占一行；不折行时直接写死跨格数，inline 声明盖过断点规则，列因此在任何宽度下都按权重排。
    fn column_style(&self, weight: u16) -> Option<String> {
        match (self.wrap, weight) {
            (true, 1) => None,
            (true, weight) => Some(format!("--kxed-span-md:{weight}")),
            (false, weight) => Some(format!("grid-column:span {weight}")),
        }
    }
}

crate::sdui::schema::impl_schema_render!(Split);

/// entry 单独占一列时要自带 `<dl>`：dt 与 dd 只能出现在定义列表里，直接铺在列容器下会产出非法 DOM。
struct EntryColumn(Box<dyn InfolistEntry>);

impl SchemaComponent for EntryColumn {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = ElementKind::INFOLIST.default_classes();
        let surface_name = Surface::Plain.name();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            render_entry(self.0.as_ref(), ctx, s);
        });
        sink.render(crate::view! {
            <dl class={class} data-kxed-surface={surface_name}>{&body}</dl>
        });
    }
}
