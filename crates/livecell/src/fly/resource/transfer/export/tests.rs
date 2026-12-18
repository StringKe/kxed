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

/// 按站点分标签的列表；`tabs_fail` 模拟应用查不到 viewer 可见站点。
struct SiteVisits {
    tabs_fail: bool,
}

impl ResourceContract for SiteVisits {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Visit".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/visits")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("site").label("Site"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn filter_tabs(
        &self,
        _viewer: &Viewer,
    ) -> Result<crate::sdui::table::FilterTabs, ResourceError> {
        if self.tabs_fail {
            return Err(ResourceError::failed("sites are unavailable"));
        }
        Ok(crate::sdui::table::FilterTabs::make(["a", "b"].map(
            |site| crate::sdui::table::TableTab::make(site, site).filter("site", json!(site)),
        )))
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = [(1, "a"), (2, "b"), (3, "a")]
            .map(|(id, site)| json!({"id": id, "site": site}))
            .to_vec();
        Ok(crate::sdui::table::RecordSource::load(&MemoryRecords::new(rows), query).await?)
    }
}

async fn export_csv(resource: SiteVisits, query: &str) -> Result<String, ResourceError> {
    let request = TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: Default::default(),
        query: Some(query.to_owned()),
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(resource),
        SiteVisits::routes(),
        &request,
        &TransferFormats::csv_only(),
    )
    .await?;
    let chunks: Vec<_> = download.body.collect().await;
    let bytes: Vec<u8> = chunks
        .into_iter()
        .flat_map(|chunk| chunk.unwrap())
        .collect();
    Ok(String::from_utf8(bytes).unwrap())
}

#[tokio::test]
async fn an_export_stays_inside_the_active_tab_and_fails_when_tabs_cannot_load() {
    for (tab, rows) in [("a", "a\na\n"), ("b", "b\n")] {
        let query = format!("visits_tab={tab}");
        let csv = export_csv(SiteVisits { tabs_fail: false }, &query)
            .await
            .expect("export selected tab");
        assert_eq!(csv, format!("\u{feff}Site\n{rows}"));

        let error = export_csv(SiteVisits { tabs_fail: true }, &query)
            .await
            .expect_err("an export without its tabs must not fall back to every site");
        assert_eq!(error.message(), "sites are unavailable");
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

struct BatchedExportResource {
    total_rows: usize,
    row_access_calls: Arc<std::sync::atomic::AtomicUsize>,
    batch_sizes: Arc<Mutex<Vec<usize>>>,
    mismatched_len: bool,
}

impl ResourceContract for BatchedExportResource {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Click".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/clicks")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("id").label("ID"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, id: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        if id.is_some() {
            self.row_access_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(ResourceAccess::all())
    }

    async fn authorize_batch(
        &self,
        _: &Viewer,
        ids: &[i64],
    ) -> Result<Vec<ResourceAccess>, ResourceError> {
        self.batch_sizes.lock().unwrap().push(ids.len());
        if self.mismatched_len {
            return Ok(vec![ResourceAccess::all()]);
        }
        Ok(ids
            .iter()
            .map(|id| {
                if id % 2 == 0 {
                    ResourceAccess::all()
                } else {
                    ResourceAccess::none()
                }
            })
            .collect())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Value> = (1..=self.total_rows as i64)
            .map(|id| json!({"id": id}))
            .collect();
        Ok(crate::sdui::table::RecordSource::load(&MemoryRecords::new(rows), query).await?)
    }
}

#[tokio::test]
async fn export_uses_authorize_batch_per_page_instead_of_per_row_access() {
    let row_access_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let resource = BatchedExportResource {
        total_rows: 250,
        row_access_calls: row_access_calls.clone(),
        batch_sizes: batch_sizes.clone(),
        mismatched_len: false,
    };
    let request = TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(resource),
        BatchedExportResource::routes(),
        &request,
        &TransferFormats::csv_only(),
    )
    .await
    .unwrap();
    let bytes: Vec<u8> = download
        .body
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flat_map(|chunk| chunk.unwrap())
        .collect();
    let csv = String::from_utf8(bytes).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 1 + 125, "header plus 125 even rows");
    assert_eq!(
        row_access_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "per-row access must not be called when authorize_batch is overridden"
    );
    assert_eq!(batch_sizes.lock().unwrap().as_slice(), &[100, 100, 50]);
}

#[tokio::test]
async fn export_aborts_fail_closed_when_authorize_batch_returns_wrong_length() {
    let resource = BatchedExportResource {
        total_rows: 3,
        row_access_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        batch_sizes: Arc::new(Mutex::new(Vec::new())),
        mismatched_len: true,
    };
    let request = TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(resource),
        BatchedExportResource::routes(),
        &request,
        &TransferFormats::csv_only(),
    )
    .await
    .unwrap();
    let chunks: Vec<Result<Vec<u8>, String>> = download.body.collect().await;
    assert!(
        chunks.iter().any(Result::is_err),
        "mismatched authorize_batch length must abort the export"
    );
}

#[tokio::test]
async fn export_carries_off_url_batch_filter_via_fref_and_rejects_expired_or_foreign_refs() {
    #[derive(Clone)]
    struct BatchMembersResource;

    impl ResourceContract for BatchMembersResource {
        type Record = Value;
        type Id = u64;
        fn label() -> String {
            "Member".to_owned()
        }
        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/members")
        }
        fn table(state: &TableState) -> Table {
            Table::make(state)
                .column(TextColumn::make("account").label("Account"))
                .advanced_search(crate::sdui::AdvancedSearch::new().section("批量查找", |s| {
                    s.full_width(crate::sdui::BatchTextFilter::make("accounts").label("会员账号"))
                }))
        }
        fn form() -> Schema {
            Schema::new()
        }
        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }
        async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
            let all = vec![
                json!({"id": 1, "account": "u_alpha"}),
                json!({"id": 2, "account": "u_beta"}),
                json!({"id": 3, "account": "u_gamma"}),
            ];
            let wanted = query
                .filter_batch("accounts", 10_000)
                .map_err(ResourceError::from)?;
            let matched: Vec<Value> = if wanted.is_empty() {
                all
            } else {
                all.into_iter()
                    .filter(|row| wanted.iter().any(|w| row["account"] == w.as_str()))
                    .collect()
            };
            let records = matched
                .into_iter()
                .map(|row| crate::sdui::Record::new(row["id"].to_string(), row))
                .collect::<Vec<_>>();
            let total = records.len() as u64;
            Ok(RecordPage::new(records).with_total(total))
        }
    }

    let alice = Viewer::authenticated("alice").with_tenant("t1");
    let bob = Viewer::authenticated("bob").with_tenant("t1");

    // 模拟列表页提交 BatchTextFilter 后生成的导出 URL（只含短句柄 members_fref）。
    let init = TableState::new("members", Arc::new(MemoryRecords::new([])));
    let caps = BatchMembersResource::table(&init).capabilities();
    let state = init
        .declare(caps)
        .with_viewer_scope(crate::sdui::table::viewer_scope(&alice));
    let query = TableQuery::new().with_filter("accounts", json!("u_alpha, u_gamma"));
    let url = state.url_for(&query);
    let query_str = url.split_once('?').map(|(_, q)| q.to_owned()).unwrap();
    assert!(query_str.contains("members_fref="), "{query_str}");
    assert!(!query_str.contains("u_alpha"), "{query_str}");

    // 同一用户导出携带同一批条件，精确导出 2 行。
    let req_alice = TransferRequest {
        viewer: alice.clone(),
        params: Default::default(),
        query: Some(query_str.clone()),
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(BatchMembersResource),
        BatchMembersResource::routes(),
        &req_alice,
        &TransferFormats::csv_only(),
    )
    .await
    .unwrap();
    let bytes: Vec<u8> = download
        .body
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flat_map(|c| c.unwrap())
        .collect();
    let csv = String::from_utf8(bytes).unwrap();
    assert!(csv.contains("u_alpha"), "{csv}");
    assert!(csv.contains("u_gamma"), "{csv}");
    assert!(!csv.contains("u_beta"), "{csv}");

    // 跨用户盗用 fref 导出必须 fail-closed 拒绝，绝不退化为全表导出。
    let req_bob = TransferRequest {
        viewer: bob,
        params: Default::default(),
        query: Some(query_str.clone()),
        language: Default::default(),
        csrf: String::new(),
    };
    let foreign_err = run(
        Arc::new(BatchMembersResource),
        BatchMembersResource::routes(),
        &req_bob,
        &TransferFormats::csv_only(),
    )
    .await
    .err()
    .expect("foreign viewer fref must fail-closed");
    assert_eq!(foreign_err.kind(), ResourceErrorKind::Invalid);

    // 过期快照也必须 fail-closed 拒绝。
    let token = query_param(Some(&query_str), "members_fref").unwrap();
    crate::sdui::table::url::snapshot::expire_snapshot_for_test(token);
    let expired_err = run(
        Arc::new(BatchMembersResource),
        BatchMembersResource::routes(),
        &req_alice,
        &TransferFormats::csv_only(),
    )
    .await
    .err()
    .expect("expired fref must fail-closed");
    assert_eq!(expired_err.kind(), ResourceErrorKind::Invalid);
}
