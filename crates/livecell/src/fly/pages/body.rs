//! 自定义页面正文编排器与状态聚合器：`PageBody` 以流式链式调用编排各类积木与 SDUI 组件，
//! `PageState` 汇总同页多个 `FlyForm`、`FlyTable` 与自定义状态的 `schema_state()`。

use super::PageGrid;
use super::workbench::WorkbenchParts;
use crate::fly::parts::{
    FlyForm, FlyFormRender, FlyTable, PageActions, PageTabs, merge_schema_states,
};
use crate::sdui::schema::{ClosureCtx, IntoSchema, SchemaComponent, SchemaSource};
use crate::sdui::widgets::{Widget, render_widget};
use crate::sdui::{
    Alert, AssetCollector, HtmlBuffer, Infolist, RenderCtx, RenderSink, RenderSsr, Schema,
    SchemaRender, TableState,
};
use serde_json::Value;

/// 自定义页面正文编排器：同步将积木与任意 SDUI 组件写入渲染缓冲并保留资产上浮。
pub struct PageBody<'a> {
    ctx: RenderCtx<'a>,
    parts: Option<&'a dyn WorkbenchParts>,
    query_table: Option<&'a TableState>,
    buf: HtmlBuffer,
    assets: AssetCollector,
    emit_anchors: bool,
}

impl<'a> PageBody<'a> {
    pub(super) fn new(
        ctx: RenderCtx<'a>,
        parts: Option<&'a dyn WorkbenchParts>,
        query_table: Option<&'a TableState>,
        emit_anchors: bool,
    ) -> Self {
        Self {
            ctx,
            parts,
            query_table,
            buf: HtmlBuffer::new(),
            assets: AssetCollector::new(),
            emit_anchors,
        }
    }

    /// 读取当前渲染上下文（可用于解析多语言文案或读取当前 `Viewer`）。
    pub const fn ctx(&self) -> RenderCtx<'a> {
        self.ctx
    }

    /// 渲染已注册到 `PageWorkbench` 的维度切换栏。
    pub fn tabs_part(&mut self, key: &str) -> &mut Self {
        let parts = self.parts;
        self.with_sink(|ctx, sink| {
            if let Some(parts) = parts {
                parts.render_tabs(key, ctx, sink);
            }
        })
    }

    /// 渲染已注册到 `PageWorkbench` 的独立有状态表单。
    pub fn form_part(&mut self, key: &str, options: FlyFormRender) -> &mut Self {
        let parts = self.parts;
        self.with_sink(|ctx, sink| {
            if let Some(parts) = parts {
                parts.render_form(key, options, ctx, sink);
            }
        })
    }

    /// 渲染已注册到 `PageWorkbench` 的独立嵌入式表格。
    pub fn table_part(&mut self, key: &str) -> &mut Self {
        let parts = self.parts;
        self.with_sink(|ctx, sink| {
            if let Some(parts) = parts {
                parts.render_table(key, ctx, sink);
            }
        })
    }

    /// 渲染 URL 同步的顶部维度/视图切换栏（无外框，单维度隐藏时自动跳过）。
    pub fn tabs(&mut self, tabs: &PageTabs) -> &mut Self {
        self.with_sink(|ctx, sink| tabs.render_to(ctx, sink))
    }

    /// 渲染独立有状态表单（支持读写权限切换、自定义提交文案、乐观锁与上传上下文）。
    pub fn form(&mut self, form: &FlyForm, schema: Schema, options: FlyFormRender) -> &mut Self {
        let view = form.render(self.ctx, schema, options);
        self.render(view)
    }

    /// 渲染独立嵌入式数据表（支持分页、排序、筛选与空态/错误态）。
    pub fn table(&mut self, table: &FlyTable) -> &mut Self {
        let view = table.render(self.ctx);
        self.render(view)
    }

    /// 渲染页内工具区动作栏（仅输出标记 `.in_toolbar()` 且已放行的动作）。`query_link` 动作取 `query_link_table` 的查询。
    pub fn toolbar(&mut self, actions: &PageActions) -> &mut Self {
        if let Some(toolbar) = actions.toolbar_with(self.query_table) {
            self.schema(toolbar);
        }
        self
    }

    /// 渲染 12 列自由栅格块（可拼装 `Stat`、`ChartWidget`、`TableWidget`、`Alert`、`Tabs` 等）。
    pub fn grid(&mut self, grid: PageGrid) -> &mut Self {
        self.component(grid)
    }

    /// 渲染任意 `IntoSchema`（如 `Schema`、`Vec<SchemaNode>` 或闭包）。
    pub fn schema(&mut self, schema: impl IntoSchema) -> &mut Self {
        self.component(SchemaBlock(schema.into_schema()))
    }

    /// 渲染只读信息摘要列表 `Infolist`。
    pub fn infolist(&mut self, infolist: Infolist) -> &mut Self {
        self.component(infolist)
    }

    /// 渲染任意 SDUI `SchemaComponent`。
    pub fn component(&mut self, component: impl SchemaComponent) -> &mut Self {
        let view = self.ctx.render(component);
        self.render(view)
    }

    /// 渲染 `Alert` 提示块。
    pub fn alert(&mut self, alert: Alert) -> &mut Self {
        self.component(alert)
    }

    /// 条件存在时渲染 `Alert` 提示块。
    pub fn alert_some(&mut self, alert: Option<Alert>) -> &mut Self {
        if let Some(alert) = alert {
            self.alert(alert);
        }
        self
    }

    /// 渲染任意 SDUI `Widget`。
    pub fn widget(&mut self, widget: impl Widget) -> &mut Self {
        self.component(WidgetBlock(widget))
    }

    /// 渲染任意 `RenderSsr` 视图（用于自定义 `view!` 片段）。
    pub fn render(&mut self, view: impl RenderSsr) -> &mut Self {
        self.with_sink(|_, sink| sink.render(view))
    }

    /// 条件编排块：`condition` 为真时执行回调，便于保持链式结构清晰。
    pub fn when(&mut self, condition: bool, build: impl FnOnce(&mut Self)) -> &mut Self {
        if condition {
            build(self);
        }
        self
    }

    /// 高级逃生口：直接访问底层 `RenderCtx` 与 `RenderSink`。
    pub fn with_sink(
        &mut self,
        render: impl FnOnce(RenderCtx<'a>, &mut RenderSink<'_>),
    ) -> &mut Self {
        let mut sink = if self.emit_anchors {
            RenderSink::new(&mut self.buf, &mut self.assets)
        } else {
            RenderSink::ssr_clean(&mut self.buf, &mut self.assets)
        };
        render(self.ctx, &mut sink);
        self
    }

    pub(super) fn finish_into(self, target: &mut RenderSink<'_>) {
        let html = self.buf.into_string();
        if !html.is_empty() {
            target.buf.push_raw(&html);
        }
        let assets = self.assets.finish();
        target.assets.extend_assets(&assets);
    }
}

struct SchemaBlock(SchemaSource);

impl SchemaComponent for SchemaBlock {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.render(self.0.view_in(ctx));
    }
}

struct WidgetBlock<W>(W);

impl<W: Widget> SchemaComponent for WidgetBlock<W> {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render_widget(&self.0, ctx, sink);
    }
}

/// 自定义页面状态聚合器：收集同页多个 `FlyForm`、`FlyTable` 与自定义 JSON 状态并自动深度合并异步选项。
#[derive(Default)]
pub struct PageState {
    states: Vec<Value>,
}

impl PageState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn form(&mut self, form: &FlyForm) -> &mut Self {
        self.states.push(form.state());
        self
    }

    pub fn table(&mut self, table: &FlyTable) -> &mut Self {
        self.states.push(table.schema_state());
        self
    }

    pub fn value(&mut self, state: Value) -> &mut Self {
        self.states.push(state);
        self
    }

    pub fn finish(self) -> Value {
        merge_schema_states(self.states)
    }
}
