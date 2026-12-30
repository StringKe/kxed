//! 列表页顶部筛选联动汇总（`ExposesTableToWidgets` 语义）：顶部统计卡片接收当前列表 `TableQuery` 并随筛选/搜索/写操作实时重算。

use super::ListPage;
use crate::fly::resource::{ResourceContract, ResourceError};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{
    ComponentFuture, RenderCtx, RenderSink, RenderSsr, SchemaComponentExt, Stat, StatWidget, Table,
    TableQuery, Viewer, Widgets,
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
    below_filters: bool,
}

impl<R> Default for HeaderWidgetsState<R> {
    fn default() -> Self {
        Self {
            loader: None,
            widgets: None,
            last_query: None,
            below_filters: false,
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
        match loader(resource, viewer, query).await {
            Ok(widgets) if !widgets.is_empty() => self.widgets = Some(Arc::new(widgets)),
            Ok(_) | Err(_) => self.widgets = None,
        }
        self.last_query = Some(query.clone());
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

    /// 部件改排在页签与筛选之后、表格之前，适合先选条件再看指标与图表的报表页。缺省在页签与筛选上面。
    pub fn header_widgets_below_filters(mut self) -> Self {
        self.header_widgets.below_filters = true;
        self
    }

    fn visible_header_widgets(&self, below_filters: bool) -> Option<HeaderWidgets> {
        if self.header_widgets.below_filters != below_filters
            || self.error.is_some()
            || self.trash
            || self.table.has_missing_filter_ref()
        {
            return None;
        }
        self.header_widgets.widgets.clone().map(HeaderWidgets)
    }

    pub(super) fn render_header_widgets<'a>(
        &'a self,
        ctx: RenderCtx<'a>,
    ) -> Option<impl RenderSsr + 'a> {
        let widgets = self.visible_header_widgets(false)?;
        Some(crate::Lazy::new(move |sink: &mut RenderSink<'_>| {
            widgets.render_schema(&crate::sdui::resource::closure_ctx(&ctx), sink);
        }))
    }

    pub(super) fn place_header_widgets(&self, table: Table) -> Table {
        match self.visible_header_widgets(true) {
            Some(widgets) => table.below_filters(widgets),
            None => table,
        }
    }
}

struct HeaderWidgets(Arc<Widgets>);

impl SchemaComponent for HeaderWidgets {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.render(kxed_view::view! {
            <div class="kxed-list-header-widgets" data-kxed-header-widgets="true">
                {self.0.view_in(ctx)}
            </div>
        });
    }
}
