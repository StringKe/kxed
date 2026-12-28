use super::*;
use crate::fly::resource::{ResourceAccess, ResourceError};
use crate::sdui::table::{Record, RecordPage, TableQuery, TableState};
use crate::sdui::{Schema, Table, TextColumn};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingExportResource {
    total_rows: usize,
    count_calls: Arc<AtomicUsize>,
    list_calls: Arc<AtomicUsize>,
}

impl CountingExportResource {
    fn new(total_rows: usize) -> Self {
        Self {
            total_rows,
            count_calls: Arc::new(AtomicUsize::new(0)),
            list_calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl ResourceContract for CountingExportResource {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Metric".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/metrics")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("id").label("ID"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        let offset = query.offset() as usize;
        let limit = query.per_page() as usize;
        let end = (offset + limit).min(self.total_rows);
        let records = if offset >= self.total_rows {
            Vec::new()
        } else {
            (offset + 1..=end)
                .map(|id| Record::new(id.to_string(), json!({ "id": id })))
                .collect()
        };
        if query.is_simple_pagination() {
            let has_more = end < self.total_rows;
            Ok(RecordPage::new(records).with_more(has_more))
        } else {
            self.count_calls.fetch_add(1, Ordering::SeqCst);
            Ok(RecordPage::new(records).with_total(self.total_rows as u64))
        }
    }

    async fn find(&self, _: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        Ok(json!({ "id": id }))
    }
}

async fn collect_csv_lines(total_rows: usize) -> (Vec<String>, usize, usize) {
    let resource = Arc::new(CountingExportResource::new(total_rows));
    let request = TransferRequest {
        viewer: Viewer::anonymous(),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::clone(&resource),
        ResourceRoutes::new("/metrics"),
        &request,
        &TransferFormats::default(),
    )
    .await
    .expect("export should succeed");
    let mut bytes = Vec::new();
    let mut body = download.body;
    while let Some(chunk) = body.next().await {
        bytes.extend_from_slice(&chunk.expect("chunk ok"));
    }
    let text = String::from_utf8(bytes).expect("utf8 csv");
    let lines: Vec<String> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::to_owned)
        .collect();
    (
        lines,
        resource.count_calls.load(Ordering::SeqCst),
        resource.list_calls.load(Ordering::SeqCst),
    )
}

#[tokio::test]
async fn export_counts_only_once_for_1000_rows_and_exact_page_multiples() {
    for total in [1_000_usize, 200_usize] {
        let (lines, count_calls, list_calls) = collect_csv_lines(total).await;
        assert_eq!(count_calls, 1, "total={total} 应只在首页执行 1 次 COUNT");
        assert_eq!(
            list_calls,
            total / (MAX_PER_PAGE as usize),
            "total={total} 恰为整数倍时由 has_more == Some(false) 终止，不多发空页"
        );
        assert_eq!(lines.len(), total + 1, "表头 + {total} 行数据");
        assert_eq!(lines[1], "1");
        assert_eq!(lines[total], total.to_string());
    }
}

#[tokio::test]
async fn export_rejects_over_10000_rows_on_first_page() {
    let resource = Arc::new(CountingExportResource::new(MAX_EXPORT_ROWS as usize + 1));
    let request = TransferRequest {
        viewer: Viewer::anonymous(),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let err = run(
        Arc::clone(&resource),
        ResourceRoutes::new("/metrics"),
        &request,
        &TransferFormats::default(),
    )
    .await
    .err()
    .expect("over 10000 rows must be rejected");
    assert_eq!(err.kind(), ResourceErrorKind::Invalid);
    assert_eq!(resource.count_calls.load(Ordering::SeqCst), 1);
    assert_eq!(resource.list_calls.load(Ordering::SeqCst), 1);
}
