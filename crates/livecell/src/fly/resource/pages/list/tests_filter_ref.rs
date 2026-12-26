//! ListPage 面对失效 `<表>_fref` 筛选快照时的默认 fail-closed 行为：
//! 不调 `list`、不渲染未筛选页头汇总、拦截列表导出按钮，并在重置后恢复。

use super::ListPage;
use crate::fly::resource::{
    ExportAction, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    AdvancedSearch, BatchTextFilter, FILTER_RESET, FILTER_SUBMIT, FilterBar, MemoryRecords,
    RecordPage, RecordSource, Table, TableQuery, TableState,
};
use crate::sdui::{LivecellRuntime, Stat, TextColumn, Viewer};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
struct BatchMembers {
    rows: Vec<Value>,
    list_calls: Arc<AtomicUsize>,
}

impl ResourceContract for BatchMembers {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Member".to_owned()
    }

    fn table(state: &TableState) -> Table {
        let search = AdvancedSearch::new().section("批量", |s| {
            s.full_width(BatchTextFilter::make("user_ids").label("会员 ID"))
        });
        Table::make(state)
            .column(TextColumn::make("user_id").label("会员 ID"))
            .filter_bar(FilterBar::new().query().advanced_search(search))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn detail(_: &Value) -> Schema {
        Schema::new()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![ExportAction::make()]
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        MemoryRecords::new(self.rows.clone())
            .load(query)
            .await
            .map_err(|e| ResourceError::failed(e.message()))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("not found"))
    }
}

#[tokio::test]
async fn list_page_blocks_unfiltered_load_widgets_and_export_when_filter_ref_missing() {
    for subject in ["alice", "bob"] {
        for token in [
            "missing",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "%20missing%20",
        ] {
            for (page, recover) in [(1, FILTER_SUBMIT), (2, FILTER_RESET), (7, FILTER_SUBMIT)] {
                expired_snapshot(subject, token, page, recover).await;
            }
        }
    }
}

async fn expired_snapshot(subject: &str, token: &str, number: u32, recover: &str) {
    let list_calls = Arc::new(AtomicUsize::new(0));
    let widget_calls = Arc::new(AtomicUsize::new(0));
    let resource = BatchMembers {
        rows: vec![
            json!({"id": 1, "user_id": "u_001"}),
            json!({"id": 2, "user_id": "u_002"}),
        ],
        list_calls: list_calls.clone(),
    };
    let runtime = LivecellRuntime::default();
    let res_for_route = resource.clone();
    let widgets_for_route = widget_calls.clone();
    runtime
        .page("/members", move || {
            let widgets = widgets_for_route.clone();
            ListPage::with_routes(res_for_route.clone(), ResourceRoutes::new("/members"))
                .header_summary(move |_, _, _| {
                    let widgets = widgets.clone();
                    async move {
                        widgets.fetch_add(1, Ordering::SeqCst);
                        Ok(vec![Stat::make("Total", "2")])
                    }
                })
        })
        .expect("register list route");

    let viewer = Viewer::authenticated(subject);
    let mut page = runtime
        .test(
            &format!("/members?members_fref={token}&members_page={number}"),
            viewer,
        )
        .await
        .expect("mount expired filter ref");

    assert_eq!(list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(widget_calls.load(Ordering::SeqCst), 0);
    page.assert_see("The active filter snapshot has expired");
    page.assert_dont_see("u_001");
    page.assert_dont_see("u_002");

    page.call("$resource.action.export", []).await.unwrap();
    assert!(
        !page
            .effects()
            .iter()
            .any(|e| matches!(e, crate::sdui::Effect::Redirect { .. }))
    );
    assert_eq!(list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(widget_calls.load(Ordering::SeqCst), 0);
    page.call("$table.members.$filters", [json!(recover)])
        .await
        .unwrap();
    assert!(list_calls.load(Ordering::SeqCst) >= 1);
    assert!(widget_calls.load(Ordering::SeqCst) >= 1);
    page.assert_see("u_001");
    page.assert_see("u_002");
    page.call("$resource.action.export", []).await.unwrap();
    assert!(page.effects().iter().any(|e| matches!(e, crate::sdui::Effect::Redirect { url } if url.starts_with("/members/export") && !url.contains("members_fref"))));
}
