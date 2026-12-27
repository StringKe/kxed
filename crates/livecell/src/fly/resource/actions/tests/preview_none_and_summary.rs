use crate::fly::pages::{FlyPage, PageBody, PageContract};
use crate::fly::parts::FlyTable;
use crate::fly::resource::{
    ActionScope, ActionTarget, ListPage, OperationAction, OperationPreview, ResourceAccess,
    ResourceAction, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::actions::modal_open_field;
use crate::sdui::fields::TextInput;
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, Table, TableQuery, TextColumn};
use crate::sdui::{
    ComponentEvent, EventCtx, LivecellRuntime, Modal, MountCtx, PageLanguage, Schema, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct HostNoneAndSummaryItems {
    mode: Arc<Mutex<usize>>,
    previews: Arc<Mutex<Vec<u64>>>,
    runs: Arc<Mutex<Vec<u64>>>,
    bulk_runs: Arc<Mutex<Vec<Vec<u64>>>>,
    plain_runs: Arc<Mutex<Vec<u64>>>,
}

impl HostNoneAndSummaryItems {
    fn new(mode: usize) -> Self {
        Self {
            mode: Arc::new(Mutex::new(mode)),
            previews: Arc::new(Mutex::new(Vec::new())),
            runs: Arc::new(Mutex::new(Vec::new())),
            bulk_runs: Arc::new(Mutex::new(Vec::new())),
            plain_runs: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl ResourceContract for HostNoneAndSummaryItems {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Item".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/items")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("check", ActionScope::Record)
                .configure(|a| a.label("核对").modal(Modal::make("核对")))
                .also_bulk()
                .with_preview(),
            ResourceAction::new("bulk_check", ActionScope::Bulk)
                .configure(|a| a.label("批量核对").modal(Modal::make("批量核对")))
                .with_preview(),
            ResourceAction::new("plain", ActionScope::Record)
                .configure(|a| a.label("直接执行").modal(Modal::make("直接执行"))),
        ]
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

    async fn preview_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<Option<OperationPreview>, ResourceError> {
        let mode = *self.mode.lock().unwrap();
        if action == "bulk_check" {
            return Ok((mode == 3).then(|| OperationPreview::new("SAME_SUMMARY")));
        }
        let ActionTarget::Record(id) = target else {
            panic!("unexpected target {target:?}");
        };
        self.previews.lock().unwrap().push(*id);
        if mode == 0 || (mode == 1 && *id == 2) {
            return Ok(None);
        }
        if mode == 3 {
            return Ok(Some(
                OperationPreview::new("SAME_SUMMARY").affected_count(1),
            ));
        }
        Ok(Some(
            OperationPreview::new(format!("SUMMARY_{id}_END"))
                .affected_count(1)
                .detail(format!("INFO_{id}_END")),
        ))
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        match (action, target) {
            ("check", ActionTarget::Record(id)) => self.runs.lock().unwrap().push(*id),
            ("bulk_check", ActionTarget::Bulk(ids)) => {
                self.bulk_runs.lock().unwrap().push(ids.clone());
            }
            ("plain", ActionTarget::Record(id)) => self.plain_runs.lock().unwrap().push(*id),
            _ => panic!("unexpected action {action} target {target:?}"),
        }
        Ok(())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![
            json!({"id": 1, "name": "甲"}),
            json!({"id": 2, "name": "乙"}),
            json!({"id": 91, "name": "丙"}),
            json!({"id": 92, "name": "丁"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "name": format!("项{id}")}))
    }
}

#[tokio::test]
async fn host_also_bulk_preview_all_none_partial_none_and_distinct_summaries() {
    for mode in 0..3 {
        let items = HostNoneAndSummaryItems::new(mode);
        let runtime = LivecellRuntime::default();
        let c = items.clone();
        runtime
            .page(
                HostNoneAndSummaryItems::routes().index_pattern(),
                move || ListPage::make(c.clone()),
            )
            .unwrap();
        let mut page = runtime.test("/items", Viewer::anonymous()).await.unwrap();

        page.set("field:$table.items.selected", json!(["1", "2"]))
            .sync()
            .await
            .unwrap();
        page.set(
            format!("field:{}", modal_open_field("$resource.action.check")),
            true,
        )
        .sync()
        .await
        .unwrap();
        page.call("$resource.action.check.preview", [])
            .await
            .unwrap();

        assert_eq!(*items.previews.lock().unwrap(), vec![1, 2], "mode={mode}");
        assert!(
            items.runs.lock().unwrap().is_empty(),
            "mode={mode} 确认前不得写入"
        );
        let html = page.html();
        assert!(
            html.contains("data-kxed-preview-pending=\"true\""),
            "mode={mode}: {html}"
        );
        assert!(
            html.contains("(2)"),
            "mode={mode} 确认框受影响数必须涵盖全部目标: {html}"
        );
        match mode {
            0 => {
                assert!(html.contains("Record 1: no preview details"), "{html}");
                assert!(html.contains("Record 2: no preview details"), "{html}");
            }
            1 => {
                assert!(html.contains("SUMMARY_1_END"), "{html}");
                assert!(html.contains("INFO_1_END"), "{html}");
                assert!(html.contains("Record 2: no preview details"), "{html}");
            }
            2 => {
                assert!(html.contains("SUMMARY_1_END"), "{html}");
                assert!(html.contains("INFO_1_END"), "{html}");
                assert!(html.contains("SUMMARY_2_END"), "{html}");
                assert!(html.contains("INFO_2_END"), "{html}");
            }
            _ => unreachable!(),
        }

        page.call("$resource.action.check", []).await.unwrap();
        assert_eq!(*items.runs.lock().unwrap(), vec![1, 2], "mode={mode}");
    }
}

#[tokio::test]
async fn native_bulk_none_preview_waits_for_confirm_and_plain_action_unchanged() {
    let items = HostNoneAndSummaryItems::new(0);
    let runtime = LivecellRuntime::default();
    let c = items.clone();
    runtime
        .page(
            HostNoneAndSummaryItems::routes().index_pattern(),
            move || ListPage::make(c.clone()),
        )
        .unwrap();
    let mut page = runtime.test("/items", Viewer::anonymous()).await.unwrap();

    page.set("field:$table.items.selected", json!(["1", "2"]))
        .sync()
        .await
        .unwrap();
    page.set(
        format!("field:{}", modal_open_field("$resource.action.bulk_check")),
        true,
    )
    .sync()
    .await
    .unwrap();
    page.call("$resource.action.bulk_check.preview", [])
        .await
        .unwrap();
    assert!(items.bulk_runs.lock().unwrap().is_empty());
    let html = page.html();
    assert!(
        html.contains("data-kxed-preview-pending=\"true\""),
        "{html}"
    );
    assert!(html.contains("(2)"), "{html}");
    assert!(html.contains("Record 1: no preview details"), "{html}");
    assert!(html.contains("Record 2: no preview details"), "{html}");
    page.call("$resource.action.bulk_check", []).await.unwrap();
    assert_eq!(*items.bulk_runs.lock().unwrap(), vec![vec![1, 2]]);

    page.set(
        format!("field:{}", modal_open_field("$resource.action.plain:1")),
        true,
    )
    .sync()
    .await
    .unwrap();
    page.call("$resource.action.plain", [json!("1")])
        .await
        .unwrap();
    assert_eq!(*items.plain_runs.lock().unwrap(), vec![1]);
}

struct SummaryBoard(FlyTable);

impl PageContract for SummaryBoard {
    fn route() -> &'static str {
        "/board"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "看板".to_owned()
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.0.mount(ctx).await
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let _ = self.0.handle_event(&event, ctx).await;
        Ok(())
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.table(&self.0);
    }
}

#[tokio::test]
async fn standalone_operation_also_bulk_preserves_every_summary_and_detail() {
    let handlers = Arc::new(Mutex::new(Vec::<u64>::new()));
    let handlers_for_page = handlers.clone();
    let runtime = LivecellRuntime::default();
    runtime
        .page("/board", move || {
            let h = handlers_for_page.clone();
            let op = OperationAction::<u64>::record("check")
                .configure(|a| a.label("核对").modal(Modal::make("核对")))
                .also_bulk()
                .preview(|ctx| {
                    let target = ctx.target().clone();
                    Box::pin(async move {
                        let ActionTarget::Record(id) = target else {
                            panic!("expected Record target");
                        };
                        Ok(OperationPreview::new(format!("SUMMARY_{id}_END"))
                            .detail(format!("INFO_{id}_END")))
                    })
                })
                .handler(move |ctx| {
                    let h = h.clone();
                    let target = ctx.target().clone();
                    Box::pin(async move {
                        let ActionTarget::Record(id) = target else {
                            panic!("expected Record target");
                        };
                        h.lock().unwrap().push(id);
                        Ok(())
                    })
                });
            let rows = MemoryRecords::new(vec![
                json!({"id": 1, "name": "甲"}),
                json!({"id": 2, "name": "乙"}),
            ]);
            let table = FlyTable::new("items", rows, |s| {
                Table::make(s).column(TextColumn::make("name"))
            })
            .without_url_sync()
            .actions(vec![op.into()]);
            FlyPage::new(SummaryBoard(table))
        })
        .unwrap();
    let mut page = runtime.test("/board", Viewer::anonymous()).await.unwrap();

    page.set("field:$table.items.selected", json!(["1", "2"]))
        .sync()
        .await
        .unwrap();
    page.set(
        format!("field:{}", modal_open_field("fly-action:items:check")),
        true,
    )
    .sync()
    .await
    .unwrap();
    page.call("fly_action:items:check.preview", [])
        .await
        .unwrap();
    assert!(handlers.lock().unwrap().is_empty());
    let html = page.html();
    assert!(html.contains("SUMMARY_1_END"), "{html}");
    assert!(html.contains("INFO_1_END"), "{html}");
    assert!(html.contains("SUMMARY_2_END"), "{html}");
    assert!(html.contains("INFO_2_END"), "{html}");
    assert!(html.contains("(2)"), "{html}");

    page.call("fly_action:items:check", []).await.unwrap();
    assert_eq!(*handlers.lock().unwrap(), vec![1, 2]);
}

#[tokio::test]
async fn same_summary_lists_every_target_id_across_selections_single_and_native_bulk() {
    let items = HostNoneAndSummaryItems::new(3);
    let runtime = LivecellRuntime::default();
    let c = items.clone();
    runtime
        .page(
            HostNoneAndSummaryItems::routes().index_pattern(),
            move || ListPage::make(c.clone()),
        )
        .unwrap();
    let mut page = runtime.test("/items", Viewer::anonymous()).await.unwrap();

    // 1. also_bulk 选 [1, 2] 与 [91, 92] 返回相同摘要 SAME_SUMMARY 且无明细：必须分别列出目标标识。
    for (selected, expected) in [
        (json!(["1", "2"]), [1_u64, 2]),
        (json!(["91", "92"]), [91, 92]),
    ] {
        page.set("field:$table.items.selected", selected)
            .sync()
            .await
            .unwrap();
        page.set(
            format!("field:{}", modal_open_field("$resource.action.check")),
            true,
        )
        .sync()
        .await
        .unwrap();
        page.call("$resource.action.check.preview", [])
            .await
            .unwrap();
        let html = page.html();
        assert!(
            html.contains("SAME_SUMMARY") && html.contains("(2)"),
            "{html}"
        );
        for id in expected {
            assert!(
                html.contains(&format!("Record {id}: SAME_SUMMARY")),
                "{html}"
            );
        }
        if expected == [91, 92] {
            assert!(!html.contains("Record 1: SAME_SUMMARY"), "{html}");
        }
        page.call("$resource.action.check", []).await.unwrap();
    }
    assert_eq!(*items.runs.lock().unwrap(), vec![1, 2, 91, 92]);

    // 2. 单行 Record 与原生 Bulk 返回 SAME_SUMMARY 且无明细时，同样列出目标记录标识。
    let open_one = format!("field:{}", modal_open_field("$resource.action.check:1"));
    page.set(&open_one, true).sync().await.unwrap();
    page.call("$resource.action.check.preview", [json!("1")])
        .await
        .unwrap();
    let html = page.html();
    assert!(
        html.contains("Record 1: SAME_SUMMARY") && html.contains("(1)"),
        "{html}"
    );

    let open_bulk = format!("field:{}", modal_open_field("$resource.action.bulk_check"));
    page.set("field:$table.items.selected", json!(["1", "91"]))
        .sync()
        .await
        .unwrap();
    page.set(&open_bulk, true).sync().await.unwrap();
    page.call("$resource.action.bulk_check.preview", [])
        .await
        .unwrap();
    let html = page.html();
    assert!(
        html.contains("(2)")
            && html.contains("Record 1: SAME_SUMMARY")
            && html.contains("Record 91: SAME_SUMMARY"),
        "{html}"
    );
}

#[tokio::test]
async fn standalone_same_summary_lists_all_twelve_target_ids() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/board", || {
            let op = OperationAction::<u64>::record("check")
                .configure(|a| a.label("核对").modal(Modal::make("核对")))
                .also_bulk()
                .preview(|_| {
                    Box::pin(async { Ok(OperationPreview::new("SAME_SUMMARY").affected_count(1)) })
                })
                .handler(|_| Box::pin(async { Ok(()) }));
            let rows =
                MemoryRecords::new((1..=12).map(|id| json!({"id": id, "name": format!("项{id}")})));
            let table = FlyTable::new("items", rows, |s| {
                Table::make(s).column(TextColumn::make("name"))
            })
            .without_url_sync()
            .actions(vec![op.into()]);
            FlyPage::new(SummaryBoard(table))
        })
        .unwrap();
    let mut page = runtime.test("/board", Viewer::anonymous()).await.unwrap();
    let ids: Vec<String> = (1..=12).map(|id| id.to_string()).collect();
    let open = format!("field:{}", modal_open_field("fly-action:items:check"));
    page.set("field:$table.items.selected", json!(ids))
        .sync()
        .await
        .unwrap();
    page.set(&open, true).sync().await.unwrap();
    page.call("fly_action:items:check.preview", [])
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("(12)"), "{html}");
    for id in 1..=12 {
        assert!(
            html.contains(&format!("Record {id}: SAME_SUMMARY")),
            "{html}"
        );
    }
}
