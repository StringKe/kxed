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

type HandlerCalls = Arc<Mutex<Vec<(u64, Option<String>)>>>;

#[derive(Clone, Default)]
struct OpLog {
    previews: Arc<Mutex<Vec<u64>>>,
    handlers: HandlerCalls,
    fail_on: Arc<Mutex<Option<u64>>>,
}

impl OpLog {
    fn action(&self) -> OperationAction<u64> {
        let previews = self.previews.clone();
        let handlers = self.handlers.clone();
        let fail_on = self.fail_on.clone();
        OperationAction::<u64>::record("check")
            .configure(|a| a.label("核对").modal(Modal::make("核对")))
            .also_bulk()
            .preview(move |ctx| {
                let previews = previews.clone();
                let target = ctx.target().clone();
                Box::pin(async move {
                    let ActionTarget::Record(id) = target else {
                        panic!("record preview must receive ActionTarget::Record, got {target:?}");
                    };
                    previews.lock().unwrap().push(id);
                    Ok(OperationPreview::new(format!("先核对 #{id}"))
                        .detail(format!("记录 {id}"))
                        .confirm_token(format!("tok-{id}")))
                })
            })
            .handler(move |ctx| {
                let handlers = handlers.clone();
                let fail_on = fail_on.clone();
                let target = ctx.target().clone();
                let token = ctx.confirm_token().map(str::to_owned);
                Box::pin(async move {
                    let ActionTarget::Record(id) = target else {
                        panic!("record handler must receive ActionTarget::Record, got {target:?}");
                    };
                    handlers.lock().unwrap().push((id, token));
                    if *fail_on.lock().unwrap() == Some(id) {
                        return Err(ResourceError::invalid(format!("记录 {id} 已锁")));
                    }
                    Ok(())
                })
            })
    }

    fn preview_ids(&self) -> Vec<u64> {
        self.previews.lock().unwrap().clone()
    }

    fn handler_ids(&self) -> Vec<u64> {
        self.handlers
            .lock()
            .unwrap()
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }

    fn handler_tokens(&self) -> Vec<(u64, Option<String>)> {
        self.handlers.lock().unwrap().clone()
    }
}

struct StandaloneBoard(FlyTable);

impl PageContract for StandaloneBoard {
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

fn standalone_runtime(log: OpLog) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/board", move || {
            let rows = MemoryRecords::new(vec![
                json!({"id": 1, "name": "甲"}),
                json!({"id": 2, "name": "乙"}),
            ]);
            let table = FlyTable::new("items", rows, |s| {
                Table::make(s).column(TextColumn::make("name"))
            })
            .without_url_sync()
            .actions(vec![log.action().into()]);
            FlyPage::new(StandaloneBoard(table))
        })
        .unwrap();
    runtime
}

#[derive(Clone)]
struct StandardItems {
    log: OpLog,
    use_host_contract: bool,
}

impl ResourceContract for StandardItems {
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
        if self.use_host_contract {
            return vec![
                ResourceAction::new("check", ActionScope::Record)
                    .configure(|a| a.label("核对").modal(Modal::make("核对")))
                    .also_bulk()
                    .with_preview(),
            ];
        }
        vec![self.log.action().into()]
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
        _: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<Option<OperationPreview>, ResourceError> {
        let ActionTarget::Record(id) = target else {
            panic!("host also_bulk preview must receive Record, got {target:?}");
        };
        self.log.previews.lock().unwrap().push(*id);
        Ok(Some(OperationPreview::new(format!("宿主预览 #{id}"))))
    }

    async fn run_action(
        &self,
        _: &Viewer,
        _: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            panic!("host also_bulk run_action must receive Record, got {target:?}");
        };
        self.log.handlers.lock().unwrap().push((*id, None));
        Ok(())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![
            json!({"id": 1, "name": "甲"}),
            json!({"id": 2, "name": "乙"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "name": format!("项{id}")}))
    }
}

fn list_runtime(log: OpLog, use_host_contract: bool) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .page(StandardItems::routes().index_pattern(), move || {
            ListPage::make(StandardItems {
                log: log.clone(),
                use_host_contract,
            })
        })
        .unwrap();
    runtime
}

#[tokio::test]
async fn also_bulk_preview_fly_table_single_row() {
    let log = OpLog::default();
    let runtime = standalone_runtime(log.clone());
    let mut page = runtime.test("/board", Viewer::anonymous()).await.unwrap();

    page.set(
        format!("field:{}", modal_open_field("fly-action:items:check:1")),
        true,
    )
    .sync()
    .await
    .unwrap();
    assert!(page.html().contains("fly_action:items:check.preview"));
    page.call("fly_action:items:check", [json!("1")])
        .await
        .unwrap();
    assert!(log.handler_ids().is_empty(), "未经预览不得执行");

    page.call("fly_action:items:check.preview", [json!("1")])
        .await
        .unwrap();
    assert_eq!(log.preview_ids(), vec![1]);
    assert!(log.handler_ids().is_empty(), "预览不得执行写操作");
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    page.call("fly_action:items:check", [json!("1")])
        .await
        .unwrap();
    assert_eq!(log.handler_tokens(), vec![(1, Some("tok-1".to_owned()))]);
}

#[tokio::test]
async fn also_bulk_preview_fly_table_multi_row_guards_and_partial_failure() {
    let log = OpLog::default();
    let runtime = standalone_runtime(log.clone());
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
    assert!(page.html().contains("fly_action:items:check.preview"));

    // 伪造直接执行必须被拒绝。
    page.call("fly_action:items:check", []).await.unwrap();
    assert!(log.handler_ids().is_empty());

    // 点预览：只调用 preview，不执行 handler。
    page.call("fly_action:items:check.preview", [])
        .await
        .unwrap();
    assert!(
        log.handler_ids().is_empty(),
        "独立表多行预览不得执行写操作，实际执行: {:?}",
        log.handler_ids()
    );
    assert_eq!(log.preview_ids(), vec![1, 2]);
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    // 预览后修改勾选项再确认：必须拒绝并清空旧预览。
    page.set("field:$table.items.selected", json!(["1"]))
        .sync()
        .await
        .unwrap();
    page.call("fly_action:items:check", []).await.unwrap();
    assert!(log.handler_ids().is_empty(), "选择变化后旧预览不得执行");

    // 重新选两行预览 -> 确认执行（模拟第 2 行失败），验证逐行 token 与清理旧预览。
    *log.fail_on.lock().unwrap() = Some(2);
    page.set("field:$table.items.selected", json!(["1", "2"]))
        .sync()
        .await
        .unwrap();
    page.call("fly_action:items:check.preview", [])
        .await
        .unwrap();
    page.call("fly_action:items:check", []).await.unwrap();
    assert_eq!(
        log.handler_tokens(),
        vec![(1, Some("tok-1".to_owned())), (2, Some("tok-2".to_owned()))]
    );
    // 部分失败后旧预览已作废，再次直接确认不会重复执行。
    page.call("fly_action:items:check", []).await.unwrap();
    assert_eq!(log.handler_ids(), vec![1, 2]);
}

#[tokio::test]
async fn also_bulk_preview_list_page_single_row() {
    let log = OpLog::default();
    let runtime = list_runtime(log.clone(), false);
    let mut page = runtime.test("/items", Viewer::anonymous()).await.unwrap();

    page.set(
        format!("field:{}", modal_open_field("$resource.action.check:1")),
        true,
    )
    .sync()
    .await
    .unwrap();
    assert!(page.html().contains("$resource.action.check.preview"));
    page.call("$resource.action.check.preview", [json!("1")])
        .await
        .unwrap();
    assert_eq!(log.preview_ids(), vec![1]);
    assert!(log.handler_ids().is_empty(), "预览不得执行写操作");
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    page.call("$resource.action.check", [json!("1")])
        .await
        .unwrap();
    assert_eq!(log.handler_tokens(), vec![(1, Some("tok-1".to_owned()))]);
}

#[tokio::test]
async fn also_bulk_preview_list_page_multi_row_operation_and_host_contract() {
    // 1. OperationAction 路径（含单行勾选、两行勾选、改选择作废与逐行 confirm_token）。
    let log = OpLog::default();
    let runtime = list_runtime(log.clone(), false);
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
    assert!(page.html().contains("$resource.action.check.preview"));

    page.call("$resource.action.check", []).await.unwrap();
    assert!(log.handler_ids().is_empty(), "未经预览不得执行");

    page.call("$resource.action.check.preview", [])
        .await
        .unwrap();
    assert!(
        log.handler_ids().is_empty(),
        "标准列表页多行预览不得执行写操作"
    );
    assert_eq!(log.preview_ids(), vec![1, 2]);
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    page.call("$resource.action.check", []).await.unwrap();
    assert_eq!(
        log.handler_tokens(),
        vec![(1, Some("tok-1".to_owned())), (2, Some("tok-2".to_owned()))]
    );

    // 2. HostContract::preview_action 路径：同样逐行预览、不提前执行、确认后逐行 run_action。
    let host_log = OpLog::default();
    let host_runtime = list_runtime(host_log.clone(), true);
    let mut host_page = host_runtime
        .test("/items", Viewer::anonymous())
        .await
        .unwrap();

    host_page
        .set("field:$table.items.selected", json!(["1", "2"]))
        .sync()
        .await
        .unwrap();
    host_page
        .set(
            format!("field:{}", modal_open_field("$resource.action.check")),
            true,
        )
        .sync()
        .await
        .unwrap();
    host_page
        .call("$resource.action.check.preview", [])
        .await
        .unwrap();
    assert!(host_log.handler_ids().is_empty());
    assert_eq!(host_log.preview_ids(), vec![1, 2]);
    assert!(
        host_page
            .html()
            .contains("data-kxed-preview-pending=\"true\"")
    );

    host_page.call("$resource.action.check", []).await.unwrap();
    assert_eq!(host_log.handler_ids(), vec![1, 2]);
}
