//! 工作台托管部件条目与渲染期只读视图句柄。

use super::{FormSubmitFuture, PageScope, PageWorkbench};
use crate::fly::ResourceError;
use crate::fly::pages::PageContract;
use crate::fly::parts::{FlyForm, FlyFormRender, FlyTable, PageTabs};
use crate::sdui::table::SharedRecordSource;
use crate::sdui::{EventCtx, RenderCtx, RenderSink, Schema, SchemaRender};
use serde_json::Value;

type FormSchemaBuilder<P> = Box<dyn Fn(&P, &PageScope) -> Schema + Send + Sync>;
type FormValueLoader<P> = Box<dyn Fn(&P, &PageScope) -> Value + Send + Sync>;
type FormSubmitter<P> = Box<dyn Fn(&P, &PageScope, Value) -> FormSubmitFuture + Send + Sync>;
type TableSourceBuilder<P> = Box<dyn Fn(&P, &PageScope) -> SharedRecordSource + Send + Sync>;

pub(crate) struct TabsEntry {
    pub(crate) key: &'static str,
    pub(crate) tabs: PageTabs,
}

pub(crate) struct FormEntry<P> {
    pub(crate) key: &'static str,
    pub(crate) form: FlyForm,
    pub(crate) schema: FormSchemaBuilder<P>,
    pub(crate) load: FormValueLoader<P>,
    pub(crate) submit: FormSubmitter<P>,
}

pub(crate) struct TableEntry<P> {
    pub(crate) key: &'static str,
    pub(crate) table: FlyTable,
    pub(crate) source: TableSourceBuilder<P>,
}

/// 供 `PageBody` 渲染工作台已注册部件的对象安全桥接接口，避免 `PageBody<'a>` 引入泛型 `<P>`。
pub(crate) trait WorkbenchParts {
    fn render_tabs(&self, key: &str, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>);
    fn render_form(
        &self,
        key: &str,
        options: FlyFormRender,
        ctx: RenderCtx<'_>,
        sink: &mut RenderSink<'_>,
    );
    fn render_table(&self, key: &str, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>);
}

pub(crate) struct WorkbenchView<'a, P> {
    pub(super) workbench: &'a PageWorkbench<P>,
    pub(super) page: &'a P,
}

impl<P> WorkbenchParts for WorkbenchView<'_, P> {
    fn render_tabs(&self, key: &str, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(entry) = self.workbench.tabs.iter().find(|t| t.key == key) {
            entry.tabs.render_to(ctx, sink);
        } else {
            tracing::warn!(target: "kxed::livecell", key, "PageBody::tabs_part references unregistered tabs key");
        }
    }

    fn render_form(
        &self,
        key: &str,
        options: FlyFormRender,
        ctx: RenderCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if let Some(entry) = self.workbench.forms.iter().find(|f| f.key == key) {
            let schema = (entry.schema)(self.page, &self.workbench.scope);
            let view = entry.form.render(ctx, schema, options);
            kxed_view::RenderSsr::render_to(&view, sink);
        } else {
            tracing::warn!(target: "kxed::livecell", key, "PageBody::form_part references unregistered form key");
        }
    }

    fn render_table(&self, key: &str, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(entry) = self.workbench.tables.iter().find(|t| t.key == key) {
            let view = entry.table.render(ctx);
            kxed_view::RenderSsr::render_to(&view, sink);
        } else {
            tracing::warn!(target: "kxed::livecell", key, "PageBody::table_part references unregistered table key");
        }
    }
}

impl<P> PageWorkbench<P> {
    /// 获取已注册表单的只读引用（便于业务在 `render` 或测试中查询脏态/错误）。
    pub fn form_state(&self, key: &str) -> Option<&FlyForm> {
        self.forms.iter().find(|f| f.key == key).map(|f| &f.form)
    }

    pub fn table_state(&self, key: &str) -> Option<&FlyTable> {
        self.tables.iter().find(|t| t.key == key).map(|t| &t.table)
    }

    pub fn tabs_state(&self, key: &str) -> Option<&PageTabs> {
        self.tabs.iter().find(|t| t.key == key).map(|t| &t.tabs)
    }

    pub(crate) fn collect_schema_state(&self, state: &mut crate::fly::pages::PageState) {
        for form in &self.forms {
            state.form(&form.form);
        }
        for table in &self.tables {
            state.table(&table.table);
        }
    }

    pub(crate) fn clear(&mut self) {
        for form in &mut self.forms {
            form.form.clear();
        }
        for table in &mut self.tables {
            table.table.clear();
        }
        self.scope.clear();
    }

    /// 供需要 `SchemaRender` 的内部测试或辅助使用，保持模块导入完整。
    #[allow(dead_code)]
    fn _assert_schema_render<T: SchemaRender>() {}
}

impl<P: PageContract> PageWorkbench<P> {
    /// 后台自动刷新只读目标（`State` 与全部已注册 `FlyTable`），绝不触碰或覆盖任何 `FlyForm`。
    pub(crate) async fn refresh_readonly(
        &mut self,
        page: &mut P,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        page.sync_state(&self.scope, ctx.viewer()).await?;
        for entry in &mut self.tables {
            let source = (entry.source)(page, &self.scope);
            entry.table.reload_with_source(source, ctx).await?;
        }
        Ok(())
    }
}
