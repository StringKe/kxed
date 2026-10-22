//! 导出：按列表页同一份 `TableState` 声明解出筛选、排序与搜索，逐页经 `list` 取数，每行再按 `access(viewer, Some(id))`
//! 要求 `View`，没放行的行不写出。页码分页先看总数，超过上限在发出任何字节之前拒绝；游标分页没有总数，写到上限仍有下一页时中断下载。

use super::sheet::{self, header_chunk, write_rows};
use super::TransferRequest;
use crate::resource::access::{authorize, authorize_bounded, settle_row};
use crate::resource::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
    ResourceRoutes,
};
use futures_util::stream::{self, BoxStream, StreamExt};
use futures_util::FutureExt;
use kxed_livecell_sdui::table::{
    MemoryRecords, RecordPage, TableCapabilities, TableQuery, TableState, MAX_PER_PAGE,
};
use kxed_livecell_sdui::{cell_text, Viewer};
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
) -> Result<CsvDownload, ResourceError> {
    let defaults = match R::tree_parent() {
        Some(parent) => R::table_defaults().with_tree(parent),
        None => R::table_defaults(),
    };
    let state =
        TableState::new(routes.key(), Arc::new(MemoryRecords::new([]))).with_defaults(defaults);
    let capabilities = R::table(&state).capabilities();
    let mut state = state.declare(capabilities.clone());
    state.read_location(&routes.index(), request.query.as_deref());
    let mut query = state.query().clone();
    query.set_per_page(MAX_PER_PAGE);
    match query.uses_cursor() {
        true => query.set_cursor(None),
        false => query.set_page(1),
    }
    let columns = Arc::new(columns(&capabilities, &query));
    let first = load(resource.as_ref(), &request.viewer, &query).await?;
    if first.total().is_some_and(|total| total > MAX_EXPORT_ROWS) {
        return Err(ResourceError::builtin(
            ResourceErrorKind::Invalid,
            "fly-export-too-many",
        ));
    }
    let pager = Pager {
        resource,
        viewer: request.viewer.clone(),
        query,
        columns: columns.clone(),
        pending: Some(first),
        sent: 0,
        done: false,
    };
    let body = stream::once(async move { Ok(header_chunk(&columns)) })
        .chain(stream::unfold(pager, Pager::next))
        .boxed();
    Ok(CsvDownload {
        filename: format!("{}.csv", routes.key()),
        body,
    })
}

/// 表格声明的列；URL 里选过显隐或顺序时按那份选择，导出的就是用户此刻看到的列。
fn columns(capabilities: &TableCapabilities, query: &TableQuery) -> Vec<String> {
    let ordered = match query.column_order() {
        Some(order) => capabilities.order_columns(order),
        None => capabilities.declared_columns().to_vec(),
    };
    match query.visible_columns() {
        Some(visible) => ordered
            .into_iter()
            .filter(|name| visible.contains(name))
            .collect(),
        None => ordered,
    }
}

/// 每一页都重新检查列表权限：下载跨越多次取数，中途被撤销权限的 viewer 拿不到后面的行。
async fn load<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    query: &TableQuery,
) -> Result<RecordPage, ResourceError> {
    authorize(resource, viewer, None, ResourceOperation::List).await?;
    resource.list(viewer, query).await
}

struct Pager<R> {
    resource: Arc<R>,
    viewer: Viewer,
    query: TableQuery,
    columns: Arc<Vec<String>>,
    pending: Option<RecordPage>,
    sent: u64,
    done: bool,
}

impl<R: ResourceContract> Pager<R> {
    async fn next(mut self) -> Option<(Result<Vec<u8>, String>, Self)> {
        if self.done {
            return None;
        }
        let page = match self.pending.take() {
            Some(page) => page,
            None => match load(self.resource.as_ref(), &self.viewer, &self.query).await {
                Ok(page) => page,
                Err(error) => return Some(self.abort(error)),
            },
        };
        self.sent += page.len() as u64;
        if self.sent > MAX_EXPORT_ROWS {
            let error = ResourceError::builtin(ResourceErrorKind::Invalid, "fly-export-too-many");
            return Some(self.abort(error));
        }
        self.advance(&page);
        match self.rows(&page).await {
            Ok(rows) => Some((Ok(write_rows(rows)), self)),
            Err(error) => Some(self.abort(error)),
        }
    }

    fn abort(mut self, error: ResourceError) -> (Result<Vec<u8>, String>, Self) {
        self.done = true;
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

    /// 只写出放行了 `View` 的行；某行的终局裁决只收回这一行，可重试失败让整次下载中断。
    async fn rows(&self, page: &RecordPage) -> Result<Vec<Vec<String>>, ResourceError> {
        let candidates: Vec<(&Value, R::Id)> = page
            .records()
            .iter()
            .filter_map(|record| {
                let key = cell_text(record.value().get(R::key_field()));
                key.parse::<R::Id>().ok().map(|id| (record.value(), id))
            })
            .collect();
        let (resource, viewer) = (self.resource.as_ref(), &self.viewer);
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
                self.columns
                    .iter()
                    .map(|column| sheet::cell(lookup(value, column)))
                    .collect()
            })
            .collect())
    }
}

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, segment| value.get(segment))
}
