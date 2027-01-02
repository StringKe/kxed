use super::MAX_EXPORT_ROWS;
use super::labels;
use crate::fly::panel::ViewerTimezone;
use crate::fly::resource::access::{authorize, authorize_batch_checked};
use crate::fly::resource::transfer::format::ExportSession;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation};
use crate::sdui::table::{ExportText, MAX_PER_PAGE, RecordPage, TableQuery};
use crate::sdui::temporal::TemporalColumnKind;
use crate::sdui::{Viewer, cell_text};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// 一列的导出文字来源：状态键、状态叫法与取值改写器。
pub(super) type ColumnText = (
    fn(Option<&Value>) -> String,
    HashMap<String, String>,
    Option<ExportText>,
);

/// 每一页都重新检查列表权限：下载跨越多次取数，中途被撤销权限的 viewer 拿不到后面的行。
/// 在 `export_tz` 作用域内执行 `resource.list`，确保日期范围筛选与单元格格式化使用同一时区。
pub(super) async fn load<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    query: &TableQuery,
    export_tz: &ViewerTimezone,
) -> Result<RecordPage, ResourceError> {
    export_tz
        .clone()
        .scope(async {
            authorize(resource, viewer, None, ResourceOperation::List).await?;
            resource.list(viewer, query).await
        })
        .await
}

pub(super) struct Pager<R> {
    pub(super) resource: Arc<R>,
    pub(super) viewer: Viewer,
    pub(super) query: TableQuery,
    pub(super) columns: Arc<Vec<String>>,
    pub(super) temporal_kinds: Arc<Vec<Option<TemporalColumnKind>>>,
    pub(super) column_texts: Arc<Vec<ColumnText>>,
    pub(super) export_tz: ViewerTimezone,
    pub(super) pending: Option<RecordPage>,
    pub(super) session: Option<Box<dyn ExportSession>>,
    pub(super) sent: u64,
    pub(super) done: bool,
}

impl<R: ResourceContract> Pager<R> {
    pub(super) async fn next(mut self) -> Option<(Result<Vec<u8>, String>, Self)> {
        loop {
            if self.done {
                let session = self.session.take()?;
                return match session.finish() {
                    Ok(chunk) if chunk.is_empty() => None,
                    Ok(chunk) => Some((Ok(chunk), self)),
                    Err(error) => Some((Err(error), self)),
                };
            }
            let page = match self.pending.take() {
                Some(page) => page,
                None => match load(
                    self.resource.as_ref(),
                    &self.viewer,
                    &self.query,
                    &self.export_tz,
                )
                .await
                {
                    Ok(page) => page,
                    Err(error) => return Some(self.abort(error)),
                },
            };
            self.sent += page.len() as u64;
            if self.sent > MAX_EXPORT_ROWS {
                let error =
                    ResourceError::builtin(ResourceErrorKind::Invalid, "fly-export-too-many");
                return Some(self.abort(error));
            }
            self.advance(&page);
            let rows = match collect_rows(
                self.resource.as_ref(),
                &self.viewer,
                &self.columns,
                &self.temporal_kinds,
                &self.column_texts,
                &self.export_tz,
                &page,
            )
            .await
            {
                Ok(rows) => rows,
                Err(error) => return Some(self.abort(error)),
            };
            let session = self.session.as_mut()?;
            match session.write_rows(rows) {
                Ok(chunk) if chunk.is_empty() => continue,
                Ok(chunk) => return Some((Ok(chunk), self)),
                Err(error) => {
                    self.done = true;
                    self.session = None;
                    return Some((Err(error), self));
                }
            }
        }
    }

    fn abort(mut self, error: ResourceError) -> (Result<Vec<u8>, String>, Self) {
        self.done = true;
        self.session = None;
        (Err(error.to_string()), self)
    }

    fn advance(&mut self, page: &RecordPage) {
        let count = page.len() as u64;
        if self.query.uses_cursor() {
            match page.cursors().and_then(|cursors| cursors.next()) {
                Some(next) if count > 0 => self.query.set_cursor(Some(next.to_string())),
                _ => self.done = true,
            }
            return;
        }
        let reached = self.query.offset() + count;
        if count < u64::from(MAX_PER_PAGE)
            || page.total().is_some_and(|total| reached >= total)
            || (page.total().is_none() && self.query.is_simple_pagination() && !page.has_more())
        {
            self.done = true;
        } else {
            self.query.set_page(self.query.page() + 1);
        }
    }
}

/// 只写出放行了 `View` 的行；某行的终局裁决只收回这一行，可重试失败让整次下载中断。
async fn collect_rows<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    columns: &[String],
    temporal_kinds: &[Option<TemporalColumnKind>],
    column_texts: &[ColumnText],
    export_tz: &ViewerTimezone,
    page: &RecordPage,
) -> Result<Vec<Vec<String>>, ResourceError> {
    let candidates: Vec<(&Value, R::Id)> = page
        .records()
        .iter()
        .filter_map(|record| {
            let key = cell_text(record.value().get(R::key_field()));
            key.parse::<R::Id>().ok().map(|id| (record.value(), id))
        })
        .collect();
    let ids: Vec<R::Id> = candidates.iter().map(|(_, id)| id.clone()).collect();
    let grants = authorize_batch_checked(resource, viewer, &ids).await?;
    Ok(candidates
        .iter()
        .zip(grants)
        .filter(|(_, access)| access.allows(ResourceOperation::View))
        .map(|((value, _), _)| {
            columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    let kind = temporal_kinds.get(index).copied().flatten();
                    let cell = lookup(value, column);
                    let text = column_texts.get(index).and_then(|(key, labels, rewrite)| {
                        labels
                            .get(&key(cell))
                            .cloned()
                            .or_else(|| rewrite.as_ref()?(value, cell))
                    });
                    match text {
                        Some(text) => kxed_utils::text::sanitize_spreadsheet_cell(&text),
                        None => labels::format_export_cell(cell, kind, export_tz),
                    }
                })
                .collect()
        })
        .collect())
}

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, segment| value.get(segment))
}
