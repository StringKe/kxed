//! P1-10：自定义批量动作在框架拥有真实逐条结果时反馈成功计数与失败明细，并保持旧 ResourceContract 与普通 procedure JSON 兼容。

use super::derived::morphed;
use crate::fly::resource::{
    ActionScope, ActionTarget, BulkReport, ListPage, ResourceAccess, ResourceAction,
    ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::{
    ComponentFuture, LiveResult, LivecellRuntime, MemoryRecords, ProcedureInfo, ProcedureRunner,
    RecordPage, RecordSource, Schema, TableQuery, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::any::Any;
use std::sync::{Arc, Mutex};

const BULK_RUN: &str = "$resource.action.bulk_run";
const BULK_PROC: &str = "$resource.action.bulk_proc";
const PROC_NAME: &str = "items.bulk_proc";
const SELECTED: &str = "field:$table.bulk-items.selected";

#[derive(Clone)]
struct BulkItems {
    rows: Arc<Mutex<Vec<Value>>>,
    next_outcome: Arc<Mutex<Result<(), ResourceError>>>,
}

impl BulkItems {
    fn seeded() -> Self {
        Self {
            rows: Arc::new(Mutex::new(vec![
                json!({"id": 1, "name": "One"}),
                json!({"id": 2, "name": "Two"}),
                json!({"id": 3, "name": "Three"}),
            ])),
            next_outcome: Arc::new(Mutex::new(Ok(()))),
        }
    }

    fn set_outcome(&self, outcome: Result<(), ResourceError>) {
        *self.next_outcome.lock().unwrap() = outcome;
    }

    fn runtime(&self, proc_reply: Value) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
        assert!(runtime.set_procedure_runner(Arc::new(StaticRunner(proc_reply))));
        let items = self.clone();
        runtime
            .page(Self::routes().index_pattern(), move || {
                ListPage::make(items.clone())
            })
            .expect("list route");
        runtime
    }
}

struct StaticRunner(Value);

impl ProcedureRunner for StaticRunner {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        let reply = self.0.clone();
        Box::pin(async move { Ok(reply) })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move { Ok(vec![true; keys.len()]) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    fn describe(&self, _: &str) -> Option<ProcedureInfo> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ResourceContract for BulkItems {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Item".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/bulk-items")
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

    fn actions() -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("bulk_run", ActionScope::Bulk)
                .configure(|action| action.label("Bulk Run")),
            ResourceAction::new("bulk_proc", ActionScope::Bulk)
                .configure(|action| action.label("Bulk Proc"))
                .run(PROC_NAME),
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

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing"))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(99)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn run_action(
        &self,
        _: &Viewer,
        _: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        let outcome = self.next_outcome.lock().unwrap().clone();
        if let (ActionTarget::Bulk(ids), Err(err)) = (target, &outcome) {
            if err
                .bulk_report()
                .is_some_and(|report| !report.rolled_back && report.succeeded > 0)
            {
                let done = &ids[..err.bulk_report().unwrap().succeeded];
                self.rows
                    .lock()
                    .unwrap()
                    .retain(|row| !done.contains(&Self::record_id(row)));
            }
        }
        outcome
    }
}

#[tokio::test]
async fn bulk_action_reports_real_partial_stop_and_rollback_without_guessing_plain_errors() {
    let items = BulkItems::seeded();
    let runtime = items.runtime(json!({"ok": true}));
    let mut page = runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();

    // 1. 逐条执行三行：第 1 条成功、第 2 条失败、第 3 条未尝试。
    items.set_outcome(Err(
        ResourceError::not_found("Gone").with_bulk_report(BulkReport::stopped_at(1, "2", 1))
    ));
    let partial = page
        .set(SELECTED, json!(["1", "2", "3"]))
        .submit(BULK_RUN)
        .await
        .unwrap();
    assert!(morphed(
        partial,
        "Stopped at record 2. 1 succeeded. 1 not attempted. Gone"
    ));
    page.assert_dont_see(">One<")
        .assert_see(">Two<")
        .assert_see(">Three<");

    // 2. 整批事务回滚：明确提示未修改任何记录。
    items
        .set_outcome(Err(ResourceError::conflict("Conflict")
            .with_bulk_report(BulkReport::rolled_back_at("3", 0))));
    let rolled = page
        .set(SELECTED, json!(["2", "3"]))
        .submit(BULK_RUN)
        .await
        .unwrap();
    assert!(morphed(
        rolled,
        "Rolled back at record 3. No records were changed. Conflict"
    ));

    // 3. 反例：旧 ResourceContract 返回普通 ResourceError（无 BulkReport）时不猜测计数。
    let mut plain_page = runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();
    items.set_outcome(Err(ResourceError::failed("Plain failure")));
    let plain = plain_page
        .set(SELECTED, json!(["2", "3"]))
        .submit(BULK_RUN)
        .await
        .unwrap();
    assert!(morphed(plain, "Plain failure"));
    assert!(!morphed(plain, "not attempted"));
}

#[tokio::test]
async fn procedure_bulk_action_keeps_plain_json_compatible_and_surfaces_structured_receipt() {
    let items = BulkItems::seeded();
    let plain_runtime = items.runtime(json!({"ok": true}));
    let mut plain_page = plain_runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();
    let ok = plain_page
        .set(SELECTED, json!(["1", "2"]))
        .submit(BULK_PROC)
        .await
        .unwrap();
    assert!(morphed(ok, "Action completed"));

    // 普通业务 JSON 即使碰巧含同名 succeeded/failed 字段（无 $kxed_bulk_report 标记）也保持正常成功语义。
    let business_runtime = items.runtime(json!({
        "succeeded": 1,
        "failed": [{"id": "2", "message": "not a framework receipt"}]
    }));
    let mut business_page = business_runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();
    let business_ok = business_page
        .set(SELECTED, json!(["1", "2"]))
        .submit(BULK_PROC)
        .await
        .unwrap();
    assert!(morphed(business_ok, "Action completed"));

    let partial_runtime = items.runtime(json!({
        "$kxed_bulk_report": true,
        "succeeded": 1,
        "failed": [{"id": "2", "message": "Locked"}],
        "unattempted": 1
    }));
    let mut partial_page = partial_runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();
    let partial = partial_page
        .set(SELECTED, json!(["1", "2", "3"]))
        .submit(BULK_PROC)
        .await
        .unwrap();
    assert!(morphed(
        partial,
        "Stopped at record 2. 1 succeeded. 1 not attempted. Locked"
    ));

    // 仅 unattempted > 0（即使 failed 为空）也视为未完成中断，不误报全部成功。
    let interrupted_runtime = items.runtime(json!({
        "$kxed_bulk_report": true,
        "succeeded": 1,
        "failed": [],
        "unattempted": 2
    }));
    let mut interrupted_page = interrupted_runtime
        .test("/bulk-items", Viewer::anonymous())
        .await
        .unwrap();
    let interrupted = interrupted_page
        .set(SELECTED, json!(["1", "2", "3"]))
        .submit(BULK_PROC)
        .await
        .unwrap();
    assert!(morphed(interrupted, "1 succeeded, 2 not attempted."));
    assert!(!morphed(interrupted, "Action completed"));
}
