//! 列表页顶部筛选联动汇总（`ExposesTableToWidgets` 语义）：顶部统计卡片接收当前列表 `TableQuery` 并随筛选/搜索/写操作实时重算。

use super::ListPage;
use crate::fly::resource::hook_bridge::render_slot;
use crate::fly::resource::{ResourceContract, ResourceError, ResourcePage};
use crate::hooks::ResourceHook;
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{
    ComponentFuture, RenderSink, SchemaComponentExt, Stat, StatWidget, Table, TableQuery, Viewer,
    Widgets,
};
use std::future::Future;
use std::sync::Arc;

type WidgetsLoader<R> = Box<
    dyn for<'a> Fn(
            &'a R,
            &'a Viewer,
            &'a TableQuery,
        ) -> ComponentFuture<'a, Result<Widgets, ResourceError>>
        + Send
        + Sync,
>;

pub(super) struct HeaderWidgetsState<R> {
    loader: Option<WidgetsLoader<R>>,
    widgets: Option<Arc<Widgets>>,
    last_query: Option<TableQuery>,
}

impl<R> Default for HeaderWidgetsState<R> {
    fn default() -> Self {
        Self {
            loader: None,
            widgets: None,
            last_query: None,
        }
    }
}

impl<R: ResourceContract> HeaderWidgetsState<R> {
    pub(super) fn set_loader(&mut self, loader: WidgetsLoader<R>) {
        self.loader = Some(loader);
    }

    pub(super) fn clear(&mut self) {
        self.widgets = None;
        self.last_query = None;
    }

    pub(super) async fn refresh(&mut self, resource: &R, viewer: &Viewer, query: &TableQuery) {
        let Some(loader) = &self.loader else {
            return;
        };
        // 没有部件的结果也要留住，页头说明在它身上。
        self.widgets = loader(resource, viewer, query).await.ok().map(Arc::new);
        self.last_query = Some(query.clone());
    }

    pub(super) fn subheading(&self) -> Option<&str> {
        self.widgets.as_deref()?.current_page_subheading()
    }

    /// 把这次取数给出的问号说明与小字写进页头。
    pub(super) fn apply_page_copy(&self, mut page: ResourcePage) -> ResourcePage {
        if let Some(text) = self.subheading() {
            page = page.subheading(text);
        }
        if let Some(text) = self.widgets.as_deref().and_then(Widgets::current_page_help) {
            page = page.help(text);
        }
        page
    }

    pub(super) async fn refresh_if_scope_changed(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        query: &TableQuery,
    ) {
        if self
            .last_query
            .as_ref()
            .is_some_and(|prev| prev.has_same_scope(query))
        {
            return;
        }
        self.refresh(resource, viewer, query).await;
    }
}

impl<R: ResourceContract> ListPage<R> {
    /// 声明列表页顶部统计卡片组：每次挂载、筛选/搜索变更或写入重载时自动接收当前 `TableQuery`（已并入激活标签的附加筛选）重算。
    pub fn header_widgets<F>(mut self, loader: F) -> Self
    where
        F: for<'a> Fn(
                &'a R,
                &'a Viewer,
                &'a TableQuery,
            ) -> ComponentFuture<'a, Result<Widgets, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.header_widgets.set_loader(Box::new(loader));
        self
    }

    /// 便捷汇总钩子：按当前列表筛选条件返回一组 `Stat` 指标卡（如期初/增/减/期末余额）。
    pub fn header_summary<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&R, &Viewer, &TableQuery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<Stat>, ResourceError>> + Send + 'static,
    {
        self.header_widgets
            .set_loader(Box::new(move |resource, viewer, query| {
                let fut = loader(resource, viewer, query);
                Box::pin(async move {
                    let stats = fut.await?;
                    if stats.is_empty() {
                        return Ok(Widgets::make());
                    }
                    Ok(Widgets::make().widget(StatWidget::make().stats(stats)))
                })
            }));
        self
    }

    pub(super) async fn refresh_header_widgets(&mut self, viewer: &Viewer) {
        if self.error.is_some() || self.trash || self.table.has_missing_filter_ref() {
            self.header_widgets.clear();
            return;
        }
        self.header_widgets
            .refresh(self.resource.as_ref(), viewer, &self.table.source_query())
            .await;
    }

    pub(super) async fn refresh_header_widgets_if_scope_changed(&mut self, viewer: &Viewer) {
        if self.error.is_some() || self.trash || self.table.has_missing_filter_ref() {
            self.header_widgets.clear();
            return;
        }
        self.header_widgets
            .refresh_if_scope_changed(self.resource.as_ref(), viewer, &self.table.source_query())
            .await;
    }

    /// 这一页的表格上方排部件。只看声明不看本次取回的内容：一次没有数据时筛选留在原处，版面不跳。
    pub(super) fn has_header_widgets(&self) -> bool {
        self.header_widgets.loader.is_some() && !self.trash
    }

    /// 部件排在页签之后、表格容器之前。
    pub(super) fn place_header_widgets(&self, table: Table) -> Table {
        if !self.has_header_widgets() {
            return table;
        }
        let shown = !self.table.has_missing_filter_ref();
        let widgets = self
            .header_widgets
            .widgets
            .clone()
            .filter(|widgets| shown && !widgets.is_empty());
        table.below_filters(HeaderWidgets(widgets))
    }
}

struct HeaderWidgets(Option<Arc<Widgets>>);

impl SchemaComponent for HeaderWidgets {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(widgets) = &self.0 {
            sink.render(kxed_view::view! {
                <div class="kxed-list-header-widgets" data-kxed-header-widgets="true">
                    {widgets.view_in(ctx)}
                </div>
            });
        }
        if let Some(page) = ctx.render_ctx() {
            render_slot(page, ResourceHook::ListHeaderWidgetsAfter, None, sink);
        }
    }
}
