//! 能力门控默认 `created_at DESC` 排序矩阵与导出一致性回归测试。

use crate::fly::panel::{Panel, PanelAccess, PanelDefaults};
use crate::fly::resource::transfer::{self, TransferRequest};
use crate::fly::resource::{
    ExportAction, ListPage, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind,
};
use crate::sdui::table::{
    MemoryRecords, RecordSource, SortDirection, TableQuery, TableSort, TableState,
};
use crate::sdui::{
    DateColumn, Language, LivecellRuntime, RecordPage, Schema, Table, TextColumn, TextInput, Viewer,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// 声明了 `created_at.sortable()` 的资源：应自动继承默认 `created_at DESC` 并在列表与导出中一致生效。
#[derive(Clone, Default)]
struct TimestampedOrders {
    queries: Arc<Mutex<Vec<TableQuery>>>,
}

impl TimestampedOrders {
    fn rows() -> Vec<Value> {
        vec![
            json!({"id": 1, "title": "Old", "created_at": "2026-01-01T00:00:00Z"}),
            json!({"id": 2, "title": "New", "created_at": "2026-01-03T00:00:00Z"}),
            json!({"id": 3, "title": "Mid", "created_at": "2026-01-02T00:00:00Z"}),
        ]
    }
}

impl ResourceContract for TimestampedOrders {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Order".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title").sortable())
            .column(DateColumn::make("created_at").label("Created").sortable())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![ExportAction::make()]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(action == "export")
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.queries.lock().unwrap().push(query.clone());
        Ok(MemoryRecords::new(Self::rows()).load(query).await?)
    }
}

/// 无 `created_at` 列且后端严格拒绝任意排序的资源（模拟无该列的 `SeaOrmStore`）：默认配置下绝不能报 403。
#[derive(Clone, Default)]
struct StrictNoCreatedAt {
    queries: Arc<Mutex<Vec<TableQuery>>>,
}

impl ResourceContract for StrictNoCreatedAt {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "StrictItem".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title").label("Title"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !query.sorts().is_empty() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-error-column-unavailable",
            ));
        }
        self.queries.lock().unwrap().push(query.clone());
        Ok(MemoryRecords::new([json!({"id": 1, "title": "Safe"})])
            .load(query)
            .await?)
    }
}

/// 表头展示了 `created_at` 但未声明 `.sortable()` 的资源：同样必须安全跳过默认排序，不报 403。
#[derive(Clone, Default)]
struct UnsortableCreatedAt {
    queries: Arc<Mutex<Vec<TableQuery>>>,
}

impl ResourceContract for UnsortableCreatedAt {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "AuditView".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title"))
            .column(DateColumn::make("created_at").label("Created"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !query.sorts().is_empty() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-error-column-unavailable",
            ));
        }
        self.queries.lock().unwrap().push(query.clone());
        Ok(MemoryRecords::new([json!({
            "id": 1,
            "title": "Immutable",
            "created_at": "2026-01-01T00:00:00Z"
        })])
        .load(query)
        .await?)
    }
}

/// 通过 `table_defaults().without_default_sort()` 显式禁用默认排序的资源。
#[derive(Clone, Default)]
struct OptOutResource {
    queries: Arc<Mutex<Vec<TableQuery>>>,
}

impl ResourceContract for OptOutResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "OptOut".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title").sortable())
            .column(DateColumn::make("created_at").label("Created").sortable())
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().without_default_sort()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.queries.lock().unwrap().push(query.clone());
        Ok(RecordPage::new(Vec::new()))
    }
}

#[tokio::test]
async fn capability_gated_default_sort_applies_safely_across_resources_and_overrides() {
    let runtime = LivecellRuntime::default();
    let orders = TimestampedOrders::default();
    let strict = StrictNoCreatedAt::default();
    let unsortable = UnsortableCreatedAt::default();
    let opt_out = OptOutResource::default();
    let page_opt_out = TimestampedOrders::default();
    let page_asc = TimestampedOrders::default();

    let (registered, routes) = transfer::collect(|| {
        Panel::new("admin", "/admin", Arc::new(AllowAll))
            .resource(orders.clone())
            .resource(strict.clone())
            .resource(unsortable.clone())
            .resource(opt_out.clone())
            .page("/page-opt-out", "OptOutPage", {
                let r = page_opt_out.clone();
                move || ListPage::make(r.clone()).without_default_sort()
            })
            .page("/page-asc", "AscPage", {
                let r = page_asc.clone();
                move || ListPage::make(r.clone()).default_sort_asc("title")
            })
            .register(&runtime)
    });
    registered.expect("register default panel");

    let alice = Viewer::authenticated("alice");

    // 1. 含 created_at.sortable() 的资源自动按 created_at DESC 查询，结果 New -> Mid -> Old。
    let list = runtime
        .test("/admin/order", alice.clone())
        .await
        .expect("mount orders");
    let q = orders
        .queries
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("query");
    assert_eq!(q.sort(), Some(&TableSort::descending("created_at")));
    let html = list.html();
    let pos_new = html.find("New").expect("New");
    let pos_mid = html.find("Mid").expect("Mid");
    let pos_old = html.find("Old").expect("Old");
    assert!(pos_new < pos_mid && pos_mid < pos_old, "{html}");

    // 2. 无 created_at 与未标 sortable 的资源安全跳过默认排序，不触发 403。
    let strict_page = runtime
        .test("/admin/strictitem", alice.clone())
        .await
        .expect("mount strict");
    assert!(strict_page.html().contains("Safe"));
    assert_eq!(strict.queries.lock().unwrap().last().unwrap().sort(), None);

    let unsortable_page = runtime
        .test("/admin/auditview", alice.clone())
        .await
        .expect("mount unsortable");
    assert!(unsortable_page.html().contains("Immutable"));
    assert_eq!(
        unsortable.queries.lock().unwrap().last().unwrap().sort(),
        None
    );

    // 3. table_defaults().without_default_sort()、ListPage::without_default_sort() 与 default_sort_asc 覆写生效。
    runtime
        .test("/admin/optout", alice.clone())
        .await
        .expect("mount opt-out");
    assert_eq!(opt_out.queries.lock().unwrap().last().unwrap().sort(), None);

    runtime
        .test("/admin/page-opt-out", alice.clone())
        .await
        .expect("mount page opt-out");
    assert_eq!(
        page_opt_out.queries.lock().unwrap().last().unwrap().sort(),
        None
    );

    runtime
        .test("/admin/page-asc", alice.clone())
        .await
        .expect("mount page asc");
    assert_eq!(
        page_asc.queries.lock().unwrap().last().unwrap().sort(),
        Some(&TableSort::new("title", SortDirection::Ascending))
    );

    // 4. 导出路由自动继承生效的 PanelDefaults（created_at DESC），与列表页顺序一致。
    let export_route = routes
        .iter()
        .find(|route| route.list_pattern() == "/admin/order")
        .expect("export route");
    let download = export_route
        .export(TransferRequest {
            viewer: alice.clone(),
            params: BTreeMap::new(),
            query: None,
            language: Language::default(),
            csrf: String::new(),
        })
        .await
        .unwrap_or_else(|err| panic!("export failed {}: {}", err.status, err.document));
    let bytes: Vec<u8> = download
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect::<Vec<_>>()
        .await
        .concat();
    let csv = String::from_utf8(bytes).expect("utf8 csv");
    let titles: Vec<&str> = csv
        .lines()
        .skip(1)
        .filter_map(|line| line.split(',').next())
        .collect();
    assert_eq!(titles, vec!["New", "Mid", "Old"], "{csv}");

    // 5. PanelDefaults::without_default_sort() 全局关闭默认排序。
    let disabled_runtime = LivecellRuntime::default();
    let plain_orders = TimestampedOrders::default();
    Panel::new("plain", "/plain", Arc::new(AllowAll))
        .defaults(PanelDefaults::new().without_default_sort())
        .resource(plain_orders.clone())
        .register(&disabled_runtime)
        .expect("register plain panel");
    disabled_runtime
        .test("/plain/order", alice)
        .await
        .expect("mount plain orders");
    assert_eq!(
        plain_orders.queries.lock().unwrap().last().unwrap().sort(),
        None
    );
}
