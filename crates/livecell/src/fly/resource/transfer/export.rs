//! 导出：按列表页同一份 `TableState` 声明解出筛选、排序与搜索，逐页经 `list` 取数，每行再按 `access(viewer, Some(id))`
//! 要求 `View`，没放行的行不写出。通过可插拔 [`ExportFormat`] 按 `?format=` 切换 CSV/XLSX 等格式。

#[path = "export_labels.rs"]
mod export_labels;

use super::format::{ExportColumn, ExportSession, TransferDownload, TransferFormats};
use super::TransferRequest;
use crate::fly::panel::ViewerTimezone;
use crate::fly::resource::access::{authorize, authorize_bounded, settle_row};
use crate::fly::resource::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
    ResourceRoutes,
};
use crate::sdui::table::{MemoryRecords, RecordPage, TableQuery, TableState, MAX_PER_PAGE};
use crate::sdui::temporal::TemporalColumnKind;
use crate::sdui::{cell_text, Viewer};
use futures_util::stream::{self, BoxStream, StreamExt};
use futures_util::FutureExt;
use serde_json::Value;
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
    let defaults = match R::tree_parent() {
        Some(parent) => R::table_defaults().with_tree(parent),
        None => R::table_defaults(),
    };
    let state =
        TableState::new(routes.key(), Arc::new(MemoryRecords::new([]))).with_defaults(defaults);
    let capabilities = R::table(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location(&routes.index(), request.query.as_deref());
    // 列与列表页同一个判定：按这个 viewer 求值每列的 `visible`，URL 的列选择只能在可见列里挑。
    let table = R::table(&state);
    let columns = Arc::new(table.visible_column_names(&request.viewer));
    let temporal_kinds = Arc::new(table.visible_column_temporal_kinds(&request.viewer));
    let export_tz = resolve_export_timezone(request.query.as_deref());
    let labels = export_labels::visible_column_labels(
        &table,
        &request.viewer,
        &request.language,
        columns.len(),
    );
    let mut query = state.query().clone();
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
    let export_columns: Vec<ExportColumn> = columns
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let base = labels
                .get(index)
                .map(String::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or(name.as_str());
            let kind = temporal_kinds.get(index).copied().flatten();
            let label = export_labels::annotate_export_header(base, kind, &export_tz);
            ExportColumn {
                name: name.clone(),
                label,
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
    crate::fly::panel::timezone::scope_async(export_tz.clone(), async {
        authorize(resource, viewer, None, ResourceOperation::List).await?;
        resource.list(viewer, query).await
    })
    .await
}

fn resolve_export_timezone(query: Option<&str>) -> ViewerTimezone {
    query_param(query, "tz")
        .and_then(|raw| percent_encoding::percent_decode_str(raw).decode_utf8().ok())
        .and_then(|decoded| ViewerTimezone::new(decoded.as_ref()).ok())
        .unwrap_or_else(ViewerTimezone::current)
}

struct Pager<R> {
    resource: Arc<R>,
    viewer: Viewer,
    query: TableQuery,
    columns: Arc<Vec<String>>,
    temporal_kinds: Arc<Vec<Option<TemporalColumnKind>>>,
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
        if count < u64::from(MAX_PER_PAGE) || page.total().is_some_and(|total| reached >= total) {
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
    let grants = authorize_bounded(candidates.iter().map(|(_, id)| {
        resource
            .access(viewer, Some(id))
            .map(|decision| settle_row(decision, ResourceAccess::none()))
    }))
    .await?;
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
                    export_labels::format_export_cell(lookup(value, column), kind, export_tz)
                })
                .collect()
        })
        .collect())
}

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, segment| value.get(segment))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::resource::{ResourceAccess, ResourceError};
    use crate::sdui::table::{Record, RecordPage, TableQuery, TableState};
    use crate::sdui::{Schema, Table, TextColumn};
    use serde_json::json;
    use std::sync::Mutex;

    struct TzCapturingResource {
        seen_tzs: Arc<Mutex<Vec<String>>>,
    }

    impl ResourceContract for TzCapturingResource {
        type Record = Value;
        type Id = i64;

        fn label() -> String {
            "Event".into()
        }

        fn plural_label() -> String {
            "Events".into()
        }

        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/events")
        }

        fn table(state: &TableState) -> Table {
            Table::make(state).column(TextColumn::make("id").label("ID"))
        }

        fn form() -> Schema {
            Schema::new()
        }

        async fn access(
            &self,
            _viewer: &Viewer,
            _id: Option<&Self::Id>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn list(
            &self,
            _viewer: &Viewer,
            _query: &TableQuery,
        ) -> Result<RecordPage, ResourceError> {
            self.seen_tzs
                .lock()
                .unwrap()
                .push(ViewerTimezone::current().as_str().to_owned());
            Ok(RecordPage::new(vec![Record::new("1", json!({"id": 1}))]))
        }

        async fn find(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<Value, ResourceError> {
            Ok(json!({"id": 1}))
        }

        async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<Self::Id, ResourceError> {
            Ok(1)
        }

        async fn update(
            &self,
            _viewer: &Viewer,
            _id: &Self::Id,
            _data: &Value,
        ) -> Result<(), ResourceError> {
            Ok(())
        }

        async fn delete(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<(), ResourceError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn export_load_runs_resource_list_inside_export_timezone_scope() {
        let seen_tzs = Arc::new(Mutex::new(Vec::new()));
        let resource = TzCapturingResource {
            seen_tzs: seen_tzs.clone(),
        };
        let tz = ViewerTimezone::new("Asia/Shanghai").unwrap();
        let query = TableQuery::default();
        let page = load(&resource, &Viewer::anonymous(), &query, &tz)
            .await
            .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(seen_tzs.lock().unwrap().as_slice(), &["Asia/Shanghai"]);
    }
}
