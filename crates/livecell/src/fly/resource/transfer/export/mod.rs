//! 导出：按列表页同一份 `TableState` 声明（含 viewer 的筛选标签）解出筛选、排序、搜索与标签范围，逐页经 `list` 取数，每行再按 `access(viewer, Some(id))`
//! 要求 `View`，没放行的行不写出。通过可插拔 [`ExportFormat`] 按 `?format=` 切换 CSV/XLSX 等格式。

mod labels;
#[cfg(test)]
mod labels_tests;
mod pager;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_money;
#[cfg(test)]
mod tests_pagination;

use super::TransferRequest;
use super::format::{ExportColumn, TransferDownload, TransferFormats};
use crate::fly::panel::{PanelDefaults, ViewerTimezone};
use crate::fly::resource::{ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes};
#[cfg(test)]
use crate::sdui::Viewer;
use crate::sdui::table::{MAX_PER_PAGE, MemoryRecords, TableState};
#[cfg(test)]
use crate::sdui::table::{RecordPage, TableQuery};
use futures_util::stream::{self, BoxStream, StreamExt};
use pager::{Pager, load};
#[cfg(test)]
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
    Box::pin(run_formatted_inner(resource, routes, request, formats)).await
}

async fn run_formatted_inner<R: ResourceContract>(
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
