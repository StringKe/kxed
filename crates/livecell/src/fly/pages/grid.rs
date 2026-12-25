//! 12 列栅格布局积木：在自定义页面中按列跨度自由编排 `Stat`、`ChartWidget`、`TableWidget`、`Alert`、`Tabs` 与任意 `SchemaComponent` / `Widget`。

use crate::fly::dashboard::TableWidget;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoSchema, SchemaComponent};
use crate::sdui::widgets::{ChartWidget, Stat, StatWidget, Widget, render_widget};
use crate::sdui::{Alert, Lazy, RenderSink, Tabs};
use kxed_view::view;

type GridItemRenderFn = Box<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GridSpan {
    Full,
    DefaultCols(u8),
    Explicit(u8),
}

impl GridSpan {
    fn style(self, columns: u16) -> String {
        match self {
            Self::Full => "--kxed-span-full:1 / -1".to_owned(),
            Self::DefaultCols(span) => {
                if u16::from(span) >= columns {
                    "--kxed-span-full:1 / -1".to_owned()
                } else {
                    format!("--kxed-span:{span}")
                }
            }
            Self::Explicit(span) => {
                debug_assert!(
                    u16::from(span) <= columns,
                    "PageGrid 显式跨度 {span} 超出容器列数 {columns}"
                );
                let clamped = u16::from(span).min(columns).max(1);
                format!("--kxed-span:{clamped}")
            }
        }
    }
}

struct GridItem {
    span: GridSpan,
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

    /// 设置刚添加的块在栅格中的显式列跨度（不得超过当前 `columns`）。
    pub fn span(mut self, span: u8) -> Self {
        if let Some(last) = self.items.last_mut() {
            last.span = GridSpan::Explicit(span.max(1));
        }
        self
    }

    /// 将刚添加的块设为占满父级整行（`grid-column: 1 / -1`），在任意列数下均不产生隐式轨道。
    pub fn column_span_full(mut self) -> Self {
        if let Some(last) = self.items.last_mut() {
            last.span = GridSpan::Full;
        }
        self
    }

    /// 添加单个 `Stat` 指标块（自动包装进 `StatWidget`，12 列栅格默认 4 列，更窄列数时自动不超轨）。
    pub fn stat(self, stat: Stat) -> Self {
        self.stat_widget(StatWidget::make().stat(stat))
    }

    /// 添加 `StatWidget` 指标卡片（12 列栅格默认 4 列）。
    pub fn stat_widget(mut self, widget: StatWidget) -> Self {
        self.items.push(GridItem {
            span: GridSpan::DefaultCols(4),
            kind: "stat",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加 `ChartWidget` 图表卡片（12 列栅格默认 6 列）。
    pub fn chart(mut self, chart: ChartWidget) -> Self {
        self.items.push(GridItem {
            span: GridSpan::DefaultCols(6),
            kind: "chart",
            render: Box::new(move |ctx, sink| render_widget(&chart, ctx, sink)),
        });
        self
    }

    /// 添加 `TableWidget` 聚合表格卡片（默认占父级整行）。
    pub fn table(mut self, table: TableWidget) -> Self {
        self.items.push(GridItem {
            span: GridSpan::Full,
            kind: "table",
            render: Box::new(move |ctx, sink| render_widget(&table, ctx, sink)),
        });
        self
    }

    /// 添加 `Alert` 提示块（默认占父级整行）。
    pub fn alert(mut self, alert: Alert) -> Self {
        self.items.push(GridItem {
            span: GridSpan::Full,
            kind: "alert",
            render: Box::new(move |ctx, sink| alert.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加 `Tabs` 标签页块（默认占父级整行）。
    pub fn tabs(mut self, tabs: Tabs) -> Self {
        self.items.push(GridItem {
            span: GridSpan::Full,
            kind: "tabs",
            render: Box::new(move |ctx, sink| tabs.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加任意 SDUI `Widget`（12 列栅格默认 6 列）。
    pub fn widget(mut self, widget: impl Widget) -> Self {
        self.items.push(GridItem {
            span: GridSpan::DefaultCols(6),
            kind: "widget",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加任意 `Schema`（如 `Section`、`Infolist`、`Card` 等，默认占父级整行）。
    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        let schema = schema.into_schema();
        self.items.push(GridItem {
            span: GridSpan::Full,
            kind: "schema",
            render: Box::new(move |ctx, sink| {
                sink.render(schema.view_in(ctx));
            }),
        });
        self
    }

    /// 添加任意 SDUI `SchemaComponent`（默认占父级整行）。
    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        self.items.push(GridItem {
            span: GridSpan::Full,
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
                        style={item.span.style(self.columns)}
                    >
                        {Lazy::new(|s| (item.render)(ctx, s))}
                    </div>
                }
            </div>
        });
    }
}

#[cfg(test)]
mod tests {
    use super::PageGrid;
    use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};
    use crate::sdui::{Alert, Schema, Section, Stat, TextInput};

    #[test]
    fn two_column_page_grid_uses_full_span_for_plain_blocks_without_implicit_12_columns() {
        let html = PageGrid::new()
            .columns(2)
            .schema(Schema::new().component(Section::make("概览").child(TextInput::make("name"))))
            .alert(Alert::info("提示"))
            .stat(Stat::number("总数", 10.0))
            .render_schema_to_string(&ClosureCtx::empty());

        assert!(html.contains("--kxed-cols:2"), "{html}");
        assert!(
            html.contains("style=\"--kxed-span-full:1 / -1\""),
            "普通块与超出父列数的默认块应占父级整行: {html}"
        );
        assert!(
            !html.contains("--kxed-span:12"),
            "columns(2) 下不得输出 --kxed-span:12 制造隐式轨道: {html}"
        );
        assert!(
            !html.contains("--kxed-span:4"),
            "columns(2) 下默认 4 列指标块不得越过父列数制造隐式轨道: {html}"
        );
    }

    #[test]
    fn page_grid_column_span_full_overrides_widget_default_span() {
        let html = PageGrid::new()
            .stat(Stat::number("在线", 3.0))
            .column_span_full()
            .render_schema_to_string(&ClosureCtx::empty());

        assert!(html.contains("--kxed-cols:12"), "{html}");
        assert!(html.contains("style=\"--kxed-span-full:1 / -1\""), "{html}");
    }

    #[test]
    #[should_panic(expected = "PageGrid 显式跨度 3 超出容器列数 2")]
    fn explicit_span_exceeding_columns_panics_in_debug_builds() {
        let _ = PageGrid::new()
            .columns(2)
            .alert(Alert::info("超轨"))
            .span(3)
            .render_schema_to_string(&ClosureCtx::empty());
    }
}
