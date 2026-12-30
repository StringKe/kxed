//! 列表页下拉筛选器的选项：筛选范围变化时刷新，远程下拉的搜索与翻页只更新选项，不重新取数。

use super::ListPage;
use crate::fly::resource::ResourceContract;
use crate::fly::resource::feedback::notify_error;
use crate::sdui::table::{FilterOptionsCtx, is_filter_options_event};
use crate::sdui::{ComponentEvent, EventCtx};

impl<R: ResourceContract> ListPage<R> {
    pub(super) async fn refresh_filter_options(&mut self, ctx: &mut EventCtx<'_>) {
        let query = self.table.source_query();
        if self
            .last_filter_options_query
            .as_ref()
            .is_some_and(|prev| prev.has_same_scope(&query))
        {
            return;
        }
        let input = FilterOptionsCtx {
            viewer: ctx.viewer(),
            query: &query,
            language: &self.language,
        };
        match self
            .resource
            .table_for(&self.table)
            .load_async_filter_options(input, Some(ctx.field_store()), &mut self.filter_options)
            .await
        {
            Ok(()) => self.last_filter_options_query = Some(query),
            Err(error) => notify_error(ctx, &error),
        }
    }

    pub(super) async fn search_filter_options(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        if !is_filter_options_event(event) {
            return false;
        }
        let query = self.table.source_query();
        let input = FilterOptionsCtx {
            viewer: ctx.viewer(),
            query: &query,
            language: &self.language,
        };
        let searched = self
            .resource
            .table_for(&self.table)
            .search_filter_options(event, input, ctx.field_store(), &mut self.filter_options)
            .await;
        searched.unwrap_or_else(|error| {
            notify_error(ctx, &error);
            true
        })
    }
}
