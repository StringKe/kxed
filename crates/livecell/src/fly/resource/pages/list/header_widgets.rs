//! 列表页顶部筛选联动汇总（`ExposesTableToWidgets` 语义）：顶部统计卡片接收当前列表 `TableQuery` 并随筛选/搜索/写操作实时重算。

use super::ListPage;
use crate::fly::resource::{ResourceContract, ResourceError};
use crate::sdui::{
    ClosureCtx, ComponentFuture, RenderCtx, RenderSink, SchemaComponent, Stat, StatWidget,
    TableQuery, Viewer, Widgets,
};
use std::future::Future;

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
    widgets: Option<Widgets>,
}

impl<R> Default for HeaderWidgetsState<R> {
    fn default() -> Self {
        Self {
            loader: None,
            widgets: None,
        }
    }
}

impl<R: ResourceContract> HeaderWidgetsState<R> {
    pub(super) fn set_loader(&mut self, loader: WidgetsLoader<R>) {
        self.loader = Some(loader);
    }

    pub(super) fn clear(&mut self) {
        self.widgets = None;
    }

    pub(super) async fn refresh(&mut self, resource: &R, viewer: &Viewer, query: &TableQuery) {
        let Some(loader) = &self.loader else {
            return;
        };
        match loader(resource, viewer, query).await {
            Ok(widgets) if !widgets.is_empty() => self.widgets = Some(widgets),
            Ok(_) | Err(_) => self.widgets = None,
        }
    }

    pub(super) fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(widgets) = self.widgets.as_ref() else {
            return;
        };
        if widgets.is_empty() {
            return;
        }
        let closure_ctx = match (ctx.schema_state(), ctx.viewer()) {
            (Some(state), Some(viewer)) => ClosureCtx::for_render(
                ctx.validation_errors(),
                state,
                viewer,
                ctx.operation(),
                ctx.is_recovery_enabled(),
            ),
            _ => ClosureCtx::with_validation("", None, ctx.validation_errors()),
        }
        .with_page_language(ctx);
        sink.render(kxed_view::view! {
            <div class="kxed-list-header-widgets" data-kxed-header-widgets="true">
                {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                    widgets.render_schema(&closure_ctx, s);
                })}
            </div>
        });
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
        if self.error.is_some() || self.trash {
            self.header_widgets.clear();
            return;
        }
        self.header_widgets
            .refresh(self.resource.as_ref(), viewer, &self.table.source_query())
            .await;
    }

    pub(super) fn render_header_widgets(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.error.is_some() || self.trash {
            return;
        }
        self.header_widgets.render(ctx, sink);
    }
}
