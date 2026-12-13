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
    let csv = export_csv(SiteVisits { tabs_fail: false }, "visits_tab=b")
        .await
        .expect("export tab b");
    assert_eq!(csv, "\u{feff}Site\nb\n");

    let error = export_csv(SiteVisits { tabs_fail: true }, "visits_tab=b")
        .await
        .expect_err("an export without its tabs must not fall back to every site");
    assert_eq!(error.message(), "sites are unavailable");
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
