//! 批量动作逐条执行后有跳过或失败：确认框关闭、列表重新取数、结果看得到；只有字段校验失败才留着弹窗。

use super::derived::{field_errors, morphed};
use crate::fly::resource::{
    ActionScope, ActionTarget, BulkItemFailure, BulkReport, ListPage, ResourceAccess,
    ResourceAction, ResourceContract, ResourceError, ResourceFeedbackStore, ResourceRoutes,
};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    Alert, LivecellRuntime, MemoryRecords, Modal, RecordPage, RecordSource, Schema, TableQuery,
    TextInput, Viewer, modal_field,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const DISABLE: &str = "$resource.action.disable";
const UNBIND: &str = "$resource.action.unbind";
const CLOSE: &str = "$resource.action.close";
const SELECTED: &str = "field:$table.links.selected";

/// 应用报告「成功 1 条，跳过 1 条，失败 1 条」的几种写法。
#[derive(Clone, Copy)]
enum Receipt {
    Feedback,
    PlainError,
    Report,
    /// 回执只点名记录 3，另有没尝试的记录。
    Stopped,
    RolledBack,
}

#[derive(Clone)]
struct Links {
    rows: Arc<Mutex<Vec<Value>>>,
    feedback: ResourceFeedbackStore,
    receipt: Receipt,
}

impl Links {
    /// 1 可以停用，2 已经停用（跳过），3 执行时报错。
    fn seeded(receipt: Receipt) -> Self {
        Self {
            rows: Arc::new(Mutex::new(vec![
                json!({"id": 1, "state": "on"}),
                json!({"id": 2, "state": "off"}),
                json!({"id": 3, "state": "locked"}),
            ])),
            feedback: ResourceFeedbackStore::new(),
            receipt,
        }
    }

    fn runtime(&self) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
        runtime.set_recovery_enabled(true);
        let links = self.clone();
        runtime
            .page(Self::routes().index_pattern(), move || {
                ListPage::make(links.clone())
            })
            .expect("list route");
        runtime
    }

    fn states(&self) -> Vec<String> {
        let rows = self.rows.lock().unwrap();
        rows.iter()
            .map(|row| row["state"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl ResourceContract for Links {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Link".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/links")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("state"))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn feedback(&self) -> Option<&ResourceFeedbackStore> {
        Some(&self.feedback)
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("disable", ActionScope::Bulk)
                .configure(|action| action.label("Disable"))
                .popconfirm("Disable the selected links?"),
            ResourceAction::new("unbind", ActionScope::Bulk).configure(|action| {
                action
                    .label("Unbind")
                    .requires_confirmation()
                    .modal_heading("Unbind the selected links?")
            }),
            ResourceAction::new("close", ActionScope::Bulk).configure(|action| {
                action.label("Close").modal(
                    Modal::make("Close the selected links?").schema([TextInput::make("reason")]),
                )
            }),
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

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("missing"))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Err(ResourceError::failed("unused"))
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Err(ResourceError::failed("unused"))
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::failed("unused"))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Bulk(ids) = target else {
            panic!("bulk only, got {target:?}");
        };
        if action == "close" && data["reason"] != "expired" {
            return Err(ResourceError::validation("reason", "Unknown reason"));
        }
        let (mut done, mut skipped, mut failed) = (0, 0, Vec::new());
        for row in self.rows.lock().unwrap().iter_mut() {
            let id = Self::record_id(row);
            if !ids.contains(&id) {
                continue;
            }
            match row["state"].as_str().unwrap() {
                "on" => {
                    row["state"] = json!("off");
                    done += 1;
                }
                "off" => skipped += 1,
                _ => failed.push(BulkItemFailure::new(
                    id.to_string(),
                    Some("Locked".to_owned()),
                )),
            }
        }
        if skipped == 0 && failed.is_empty() {
            return Ok(());
        }
        let summary = format!("{done} done, {skipped} skipped, {} failed", failed.len());
        match self.receipt {
            Receipt::Feedback => {
                self.feedback.set(viewer, Alert::warning(summary));
                Ok(())
            }
            Receipt::PlainError => Err(ResourceError::invalid(summary)),
            Receipt::Report => Err(ResourceError::failed(summary)
                .with_bulk_report(BulkReport::partial(done, failed, 0))),
            Receipt::Stopped => Err(ResourceError::failed(summary)
                .with_bulk_report(BulkReport::stopped_at(done, "3", 1))),
            Receipt::RolledBack => {
                Err(ResourceError::failed(summary)
                    .with_bulk_report(BulkReport::rolled_back_at("3", 0)))
            }
        }
    }
}

/// 浏览器只在响应不带校验错误时收起气泡与弹窗，所以两种确认框都断言没有校验错误；弹窗另看重新勾选后有没有自己弹出来。
#[tokio::test]
async fn an_executed_bulk_action_closes_its_confirmation_and_reports_skips_and_failures() {
    for method in [DISABLE, UNBIND] {
        for (receipt, picked, message, kept) in [
            (Receipt::Feedback, ["1", "2"], "1 done, 1 skipped", "[]"),
            (Receipt::Feedback, ["2", "3"], "0 done, 1 skipped", "[]"),
            (Receipt::PlainError, ["1", "2"], "1 done, 1 skipped", "[]"),
            (Receipt::PlainError, ["1", "3"], "1 done, 0 skipped", "[]"),
            (
                Receipt::Report,
                ["1", "3"],
                "1 succeeded, 1 failed (3: Locked)",
                "[\"3\"]",
            ),
            (Receipt::Stopped, ["2", "3"], "Stopped at record 3", "[]"),
            (
                Receipt::RolledBack,
                ["2", "3"],
                "Rolled back at record 3",
                "[]",
            ),
        ] {
            let links = Links::seeded(receipt);
            let runtime = links.runtime();
            let mut page = runtime.test("/links", Viewer::anonymous()).await.unwrap();
            let open = format!("field:{}", modal_open_field(method));
            page.set(SELECTED, json!(picked)).sync().await.unwrap();
            if method == UNBIND {
                page.set(&open, true).sync().await.unwrap();
                page.assert_see("role=\"dialog\"");
            }

            let reply = page.submit(method).await.unwrap();
            let case = format!("{method} {picked:?} {message}");
            assert_eq!(field_errors(reply), Vec::<String>::new(), "{case}");
            let toasted = morphed(reply, message);
            assert!(toasted || page.html().contains(message), "{case}");
            page.assert_dont_see("role=\"dialog\"")
                .assert_see(&format!("\"selected\":{kept}"));
            if picked.contains(&"1") {
                assert_eq!(links.states()[0], "off", "{case}");
                page.assert_dont_see(">on<");
            }

            page.set(SELECTED, json!(["2"])).sync().await.unwrap();
            page.assert_see("class=\"kxed-action-bar-count\"")
                .assert_dont_see("role=\"dialog\"");
        }
    }
}

#[tokio::test]
async fn a_rejected_bulk_field_keeps_the_dialog_and_the_selection() {
    let links = Links::seeded(Receipt::Report);
    let runtime = links.runtime();
    let mut page = runtime.test("/links", Viewer::anonymous()).await.unwrap();
    let reason = modal_field(CLOSE, "reason");
    page.set(SELECTED, json!(["1", "2"])).sync().await.unwrap();
    page.set(format!("field:{}", modal_open_field(CLOSE)), true)
        .set(format!("field:{reason}"), "typo");
    let rejected = page.submit(CLOSE).await.unwrap();
    assert_eq!(field_errors(rejected), vec![reason.clone()]);
    page.assert_see("role=\"dialog\"")
        .assert_see("Unknown reason")
        .assert_see("value=\"typo\"");
    assert_eq!(links.states(), ["on", "off", "locked"]);

    page.set(format!("field:{reason}"), "expired");
    page.submit(CLOSE).await.unwrap();
    assert_eq!(links.states(), ["off", "off", "locked"]);
    page.assert_dont_see("role=\"dialog\"");
}
