//! `FlyTable` 下拉筛选器的选项刷新，以及远程下拉的搜索与翻页。

use super::FlyTable;
use crate::fly::ResourceError;
use crate::fly::resource::feedback::notify_error;
use crate::sdui::table::{FilterOptionsCtx, is_filter_options_event};
use crate::sdui::{ComponentEvent, EventCtx};

impl FlyTable {
    pub(super) async fn refresh_filter_options(
        &mut self,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let query = self.table.source_query();
        let input = FilterOptionsCtx {
            viewer: ctx.viewer(),
            query: &query,
            language: &self.language,
        };
        (self.build)(&self.table)
            .load_async_filter_options(input, Some(ctx.field_store()), &mut self.filter_options)
            .await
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
        let searched = (self.build)(&self.table)
            .search_filter_options(event, input, ctx.field_store(), &mut self.filter_options)
            .await;
        searched.unwrap_or_else(|error| {
            notify_error(ctx, &error);
            true
        })
    }
}
