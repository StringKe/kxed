//! 导出：按列表页同一份 `TableState` 声明（含 viewer 的筛选标签）解出筛选、排序、搜索与标签范围，逐页经 `list` 取数，每行再按 `access(viewer, Some(id))`
//! 要求 `View`，没放行的行不写出。通过可插拔 [`ExportFormat`] 按 `?format=` 切换 CSV/XLSX 等格式。

mod labels;
#[cfg(test)]
mod labels_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_money;
#[cfg(test)]
mod tests_pagination;

use super::TransferRequest;
use super::format::{ExportColumn, ExportSession, TransferDownload, TransferFormats};
use crate::fly::panel::{PanelDefaults, ViewerTimezone};
use crate::fly::resource::access::{authorize, authorize_batch_checked};
use crate::fly::resource::{
    ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use crate::sdui::table::{
    ExportText, MAX_PER_PAGE, MemoryRecords, RecordPage, TableQuery, TableState,
};
use crate::sdui::temporal::TemporalColumnKind;
use crate::sdui::{Viewer, cell_text};
use futures_util::stream::{self, BoxStream, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const MAX_EXPORT_ROWS: u64 = 10_000;

/// 下载文件名与逐块产出的 CSV 字节；某一块是 `Err` 时下载必须中断，不能当作完整文件收尾。
pub struct CsvDownload {
    pub filename: String,
    pub body: BoxStream<'static, Result<Vec<u8>, String>>,
}

pub(super) async fn run<R: ResourceContract>(
    resource: Arc<R>,
    routes: ResourceRoutes,
    request: &TransferRequest,
    formats: &TransferFormats,
) -> Result<CsvDownload, ResourceError> {
    let download = run_formatted(resource, routes, request, formats).await?;
    Ok(CsvDownload {
        filename: download.filename,
        body: download.body,
    })
}

pub(super) async fn run_formatted<R: ResourceContract>(
    resource: Arc<R>,
    routes: ResourceRoutes,
    request: &TransferRequest,
    formats: &TransferFormats,
) -> Result<TransferDownload, ResourceError> {
    let format_id = query_param(request.query.as_deref(), "format").unwrap_or("csv");
    let format = formats.find_export(format_id).ok_or_else(|| {
        ResourceError::invalid(format!("unsupported export format `{format_id}`"))
    })?;
    let base_defaults = match R::tree_parent() {
        Some(parent) => R::table_defaults()
            .with_pagination_mode(R::pagination_mode())
            .with_tree(parent),
        None => R::table_defaults().with_pagination_mode(R::pagination_mode()),
    };
    let mut state = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])))
        .with_defaults(base_defaults.clone());
    // 导出与列表页按同一套表格能力套用默认排序（`table_for` 尊重实例级列声明），下载顺序因此与页面一致。
    let capabilities = resource.table_for(&state).capabilities();
    let effective = PanelDefaults::current()
        .apply_to_table_query_for_capabilities(base_defaults, &capabilities);
    state.set_defaults(effective);
    let mut state = state.declare(capabilities);
    // 标签要先登记，`tab` 才能从地址解码；取不到标签时报错，不静默导出全部范围。
    state.declare_tabs(&resource.filter_tabs(&request.viewer).await?);
    state.set_viewer_scope(crate::sdui::table::url::viewer_scope(&request.viewer));
    state.read_location(&routes.index(), request.query.as_deref());
    if state.has_missing_filter_ref() {
        return Err(ResourceError::builtin(
            ResourceErrorKind::Invalid,
            "fly-export-filter-expired",
        ));
    }
    // 列与列表页同一个判定：按这个 viewer 求值每列的 `visible`，URL 的列选择只能在可见列里挑。
    let table = resource.table_for(&state);
    let columns = Arc::new(table.visible_column_names(&request.viewer));
    let temporal_kinds = Arc::new(table.map_visible_columns(
        &request.viewer,
        &request.language,
        |column, _| column.temporal_kind(),
    ));
    let column_texts =
        Arc::new(
            table.map_visible_columns(&request.viewer, &request.language, |column, ctx| {
                let labels: HashMap<_, _> = column.state_labels(ctx).into_iter().collect();
                (column.state_key(), labels, column.export_text())
            }),
        );
    let export_tz = ViewerTimezone::from_query(request.query.as_deref());
    let column_labels =
        table.map_visible_columns(&request.viewer, &request.language, |column, ctx| {
            column.column().header_label(ctx)
        });
    let mut query = state.source_query();
    query.set_per_page(MAX_PER_PAGE);
    match query.uses_cursor() {
        true => query.set_cursor(None),
        false => query.set_page(1),
    }
    let first = load(resource.as_ref(), &request.viewer, &query, &export_tz).await?;
    if first.total().is_some_and(|total| total > MAX_EXPORT_ROWS) {
        return Err(ResourceError::builtin(
            ResourceErrorKind::Invalid,
            "fly-export-too-many",
        ));
    }
    if !query.uses_cursor() {
        query.set_pagination_mode(crate::sdui::table::PaginationMode::Simple);
    }
    let export_columns: Vec<ExportColumn> = columns
        .iter()
        .zip(column_labels)
        .enumerate()
        .map(|(index, (name, text))| {
            let base = Some(text.trim())
                .filter(|text| !text.is_empty())
                .unwrap_or(name);
            let kind = temporal_kinds.get(index).copied().flatten();
            let label = labels::annotate_export_header(base, kind, &export_tz);
            ExportColumn {
                name: name.clone(),
                label: kxed_utils::text::sanitize_spreadsheet_cell(&label),
            }
        })
        .collect();
    let (head_chunk, session) = format
        .begin(&routes.key(), &export_columns)
        .map_err(|error| ResourceError::new(ResourceErrorKind::Failed, error))?;
    let pager = Pager {
        resource,
        viewer: request.viewer.clone(),
        query,
        columns,
        temporal_kinds,
        column_texts,
        export_tz,
        pending: Some(first),
        session: Some(session),
        sent: 0,
        done: false,
    };
    let head = (!head_chunk.is_empty()).then_some(Ok(head_chunk));
    let body = stream::iter(head)
        .chain(stream::unfold(pager, Pager::next))
        .boxed();
    Ok(TransferDownload {
        filename: format!("{}.{}", routes.key(), format.extension()),
        content_type: format.content_type().to_owned(),
        body,
    })
}

pub(super) fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    query?
        .trim_start_matches('?')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(k, _)| *k == key)
        .map(|(_, v)| v)
        .next_back()
        .filter(|v| !v.is_empty())
}

/// 每一页都重新检查列表权限：下载跨越多次取数，中途被撤销权限的 viewer 拿不到后面的行。
/// 在 `export_tz` 作用域内执行 `resource.list`，确保日期范围筛选与单元格格式化使用同一时区。
async fn load<R: ResourceContract>(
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

/// 一列的导出文字来源：状态键、状态叫法与取值改写器。
type ColumnText = (
    fn(Option<&Value>) -> String,
    HashMap<String, String>,
    Option<ExportText>,
);

struct Pager<R> {
    resource: Arc<R>,
    viewer: Viewer,
    query: TableQuery,
    columns: Arc<Vec<String>>,
    temporal_kinds: Arc<Vec<Option<TemporalColumnKind>>>,
    column_texts: Arc<Vec<ColumnText>>,
    export_tz: ViewerTimezone,
    pending: Option<RecordPage>,
    session: Option<Box<dyn ExportSession>>,
    sent: u64,
    done: bool,
}

impl<R: ResourceContract> Pager<R> {
    async fn next(mut self) -> Option<(Result<Vec<u8>, String>, Self)> {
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
