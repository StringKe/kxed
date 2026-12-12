//! 声明式 `PageSchema` 组合页：按栅格直接拼装 `Stat`/`Chart`/`TableWidget`/`Form`/`Tabs`/`Alert`，无需手写 `LiveComponent` 样板。

use super::filters::closure_ctx;
use super::TableWidget;
use crate::sdui::panel::HelpAction;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoSchema, SchemaComponent};
use crate::sdui::widgets::{render_widget, ChartWidget, Stat, StatWidget, Widget};
use crate::sdui::{
    Action, Alert, Color, ComponentEvent, ComponentFuture, EventCtx, Lazy, LiveComponent,
    LiveResult, RenderCtx, RenderSink, ResourcePage, Style, Tabs,
};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

type PageEventHandler =
    Arc<dyn Fn(ComponentEvent, Value) -> ComponentFuture<'static, LiveResult> + Send + Sync>;

type GridItemRenderFn = Box<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

struct GridItem {
    span: u8,
    kind: &'static str,
    render: GridItemRenderFn,
}

/// 声明式组合页：类似 Filament v5 `content(Schema)`，直接实现 `LiveComponent`。
pub struct PageSchema {
    title: String,
    heading: String,
    subheading: Option<String>,
    help_action: Option<HelpAction>,
    columns: u16,
    items: Vec<GridItem>,
    state: Value,
    on_event: Option<PageEventHandler>,
}

impl PageSchema {
    pub fn make(heading: impl Into<String>) -> Self {
        let heading = heading.into();
        Self {
            title: heading.clone(),
            heading,
            subheading: None,
            help_action: None,
            columns: 12,
            items: Vec::new(),
            state: Value::Null,
            on_event: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.subheading = Some(subheading.into());
        self
    }

    pub fn help_action(mut self, help: HelpAction) -> Self {
        self.help_action = Some(help);
        self
    }

    pub fn columns(mut self, columns: u16) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn state(mut self, state: Value) -> Self {
        self.state = state;
        self
    }

    /// 设置刚添加的块在栅格中的列跨度（1..=12）。
    pub fn span(mut self, span: u8) -> Self {
        if let Some(last) = self.items.last_mut() {
            last.span = span.clamp(1, 12);
        }
        self
    }

    /// 添加单个 `Stat` 指标块（自动包装进 `StatWidget`）。
    pub fn stat(self, stat: Stat) -> Self {
        self.stat_widget(StatWidget::make().stat(stat))
    }

    /// 添加 `StatWidget` 指标卡片。
    pub fn stat_widget(mut self, widget: StatWidget) -> Self {
        self.items.push(GridItem {
            span: 4,
            kind: "stat",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加 `ChartWidget` 图表卡片。
    pub fn chart(mut self, chart: ChartWidget) -> Self {
        self.items.push(GridItem {
            span: 6,
            kind: "chart",
            render: Box::new(move |ctx, sink| render_widget(&chart, ctx, sink)),
        });
        self
    }

    /// 添加 `TableWidget` 表格卡片。
    pub fn table(mut self, table: TableWidget) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "table",
            render: Box::new(move |ctx, sink| render_widget(&table, ctx, sink)),
        });
        self
    }

    /// 添加表单 `Schema` 块。
    pub fn form(mut self, schema: impl IntoSchema) -> Self {
        let schema = schema.into_schema();
        self.items.push(GridItem {
            span: 12,
            kind: "form",
            render: Box::new(move |ctx, sink| {
                sink.buf.push_static("<div class=\"kxed-page-schema-form\">");
                schema.get(ctx).render(ctx, sink);
                sink.buf.push_static("</div>");
            }),
        });
        self
    }

    /// 添加带提交按钮的表单 `Schema` 块。
    pub fn form_with_action(
        mut self,
        schema: impl IntoSchema,
        submit_label: impl Into<String>,
        action: impl Into<String>,
    ) -> Self {
        let schema = schema.into_schema();
        let submit = Action::make(action.into())
            .label(submit_label.into())
            .color(Color::Primary);
        self.items.push(GridItem {
            span: 12,
            kind: "form",
            render: Box::new(move |ctx, sink| {
                sink.buf.push_static("<div class=\"kxed-page-schema-form\">");
                schema.get(ctx).render(ctx, sink);
                sink.buf
                    .push_static("<div class=\"kxed-page-schema-form-actions\">");
                submit.render_schema(ctx, sink);
                sink.buf.push_static("</div></div>");
            }),
        });
        self
    }

    /// 添加 `Tabs` 标签页块。
    pub fn tabs(mut self, tabs: Tabs) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "tabs",
            render: Box::new(move |ctx, sink| tabs.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加 `Alert` 提示块。
    pub fn alert(mut self, alert: Alert) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "alert",
            render: Box::new(move |ctx, sink| alert.render_schema(ctx, sink)),
        });
        self
    }

    /// 添加任意 SDUI `Widget`。
    pub fn widget(mut self, widget: impl Widget) -> Self {
        self.items.push(GridItem {
            span: 6,
            kind: "widget",
            render: Box::new(move |ctx, sink| render_widget(&widget, ctx, sink)),
        });
        self
    }

    /// 添加任意 SDUI `SchemaComponent`。
    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        self.items.push(GridItem {
            span: 12,
            kind: "component",
            render: Box::new(move |ctx, sink| component.render_schema(ctx, sink)),
        });
        self
    }

    /// 绑定轻量事件处理闭包，处理表单提交或自定义动作而无需手写 `LiveComponent`。
    pub fn on_event<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(ComponentEvent, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult> + Send + 'static,
    {
        self.on_event = Some(Arc::new(move |event, store| {
            Box::pin(handler(event, store))
        }));
        self
    }
}

impl LiveComponent for PageSchema {
    fn title(&self) -> Option<String> {
        Some(self.title.clone())
    }

    fn heading(&self) -> Option<String> {
        Some(self.heading.clone())
    }

    fn subheading(&self) -> Option<String> {
        self.subheading.clone()
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(handler) = &self.on_event {
            let store = ctx.field_store().clone();
            handler(event, store).await?;
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut page = ResourcePage::make(self.heading.clone()).title(self.title.clone());
        if let Some(subheading) = &self.subheading {
            page = page.subheading(subheading.clone());
        }
        if let Some(help) = &self.help_action {
            page = page.action(help.clone());
        }
        let closure_ctx = closure_ctx(&ctx, &self.state);
        page.render(
            &ctx,
            Lazy(|sink: &mut crate::RenderSink<'_>| {
                sink.buf.push_static("<div class=\"");
                sink.buf.push_attr_escaped(ElementKind::GRID.default_classes());
                sink.buf.push_static(
                    " kxed-page-schema\" data-kxed-page-schema=\"true\" style=\"--kxed-cols:",
                );
                sink.buf.push_u64(u64::from(self.columns));
                sink.buf.push_static("\">");
                for item in &self.items {
                    sink.buf
                        .push_static("<div class=\"kxed-page-schema-item\" data-kxed-block-kind=\"");
                    sink.buf.push_attr_escaped(item.kind);
                    sink.buf.push_static("\" style=\"grid-column:span ");
                    sink.buf.push_u64(u64::from(item.span));
                    sink.buf.push_static("\">");
                    (item.render)(&closure_ctx, sink);
                    sink.buf.push_static("</div>");
                }
                sink.buf.push_static("</div>");
            }),
            sink,
        );
    }

    fn schema_state(&self) -> Value {
        self.state.clone()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
