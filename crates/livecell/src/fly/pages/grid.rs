//! 12 列栅格布局积木：在自定义页面中按列跨度自由编排 `Stat`、`ChartWidget`、`TableWidget`、`Alert`、`Tabs` 与任意 `SchemaComponent` / `Widget`。

use crate::fly::dashboard::TableWidget;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoSchema, SchemaComponent};
use crate::sdui::widgets::{render_widget, ChartWidget, Stat, StatWidget, Widget};
use crate::sdui::{Alert, Lazy, RenderSink, Tabs};
use kxed_view::view;

type GridItemRenderFn = Box<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

struct GridItem {
    span: u8,
    kind: &'static str,
    render: GridItemRenderFn,
}

/// 声明式栅格容器：实现 `SchemaComponent`，可直接嵌入 [`super::PageBody::grid`] 或任意 `Schema`。
pub struct PageGrid {
    columns: u16,
    items: Vec<GridItem>,
}

impl Default for PageGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl PageGrid {
    pub fn new() -> Self {
        Self {
            columns: 12,
            items: Vec::new(),
        }
    }

    pub fn columns(mut self, columns: u16) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 设置刚添加的块在栅格中的列跨度（1..=12）。
    pub fn span(mut self, span: u8) -> Self {
        if let Some(last) = self.items.last_mut() {
            last.span = span.clamp(1, 12);
        }
        self
    }

    /// 添加单个 `Stat` 指标块（自动包装进 `StatWidget`，默认 4 列）。
    pub fn stat(self, stat: Stat) -> Self {
        self.stat_widget(StatWidget::make().stat(stat))
    }

    /// 添加 `StatWidget` 指标卡片（默认 4 列）。
    pub fn stat_widget(mut self, widget: StatWidget) -> Self {
        self.items.push(GridItem {
            span: 4,
            kind: "stat",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加 `ChartWidget` 图表卡片（默认 6 列）。
    pub fn chart(mut self, chart: ChartWidget) -> Self {
        self.items.push(GridItem {
            span: 6,
            kind: "chart",
            render: Box::new(move |ctx, sink| render_widget(&chart, ctx, sink)),
        });
        self
    }

    /// 添加 `TableWidget` 聚合表格卡片（默认 12 列）。
    pub fn table(mut self, table: TableWidget) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "table",
            render: Box::new(move |ctx, sink| render_widget(&table, ctx, sink)),
        });
        self
    }

    /// 添加 `Alert` 提示块（默认 12 列）。
    pub fn alert(mut self, alert: Alert) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "alert",
            render: Box::new(move |ctx, sink| alert.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加 `Tabs` 标签页块（默认 12 列）。
    pub fn tabs(mut self, tabs: Tabs) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "tabs",
            render: Box::new(move |ctx, sink| tabs.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加任意 SDUI `Widget`（默认 6 列）。
    pub fn widget(mut self, widget: impl Widget) -> Self {
        self.items.push(GridItem {
            span: 6,
            kind: "widget",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加任意 `Schema`（如 `Section`、`Infolist`、`Card` 等，默认 12 列）。
    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        let schema = schema.into_schema();
        self.items.push(GridItem {
            span: 12,
            kind: "schema",
            render: Box::new(move |ctx, sink| {
                sink.render(schema.view_in(ctx));
            }),
        });
        self
    }

    /// 添加任意 SDUI `SchemaComponent`（默认 12 列）。
    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "component",
            render: Box::new(move |ctx, sink| component.render_schema(ctx, sink)),
        });
        self
    }
}

impl SchemaComponent for PageGrid {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.items.is_empty() {
            return;
        }
        let grid_class = format!("{} kxed-page-grid", ElementKind::GRID.default_classes());
        let grid_style = format!("--kxed-cols:{}", self.columns);
        sink.render(view! {
            <div
                class=grid_class
                data-kxed-page-grid="true"
                style=grid_style
            >
                @for (idx, item) in self.items.iter().enumerate() key=idx {
                    <div
                        class="kxed-page-grid-item"
                        data-kxed-block-kind=item.kind
                        style={format!("--kxed-span:{}", item.span)}
                    >
                        {Lazy::new(|s| (item.render)(ctx, s))}
                    </div>
                }
            </div>
        });
    }
}
