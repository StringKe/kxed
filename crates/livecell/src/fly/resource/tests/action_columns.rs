//! 动作驱动行内列、行尾槽位释放与嵌入式关联子表命名空间隔离的 Fly 端到端集成测试。

use crate::fly::resource::{
    ActionScope, ActionTarget, EmbeddedRelation, ListPage, ResourceAccess, ResourceAction,
    ResourceContract, ResourceError, ResourceRoutes, ViewPage,
};
use crate::sdui::table::{Record, RecordPage, TableState};
use crate::sdui::{
    ActionSelectColumn, ActionToggleColumn, Color, Effect, LivecellRuntime, Modal, Schema,
    SelectOption, Table, TableQuery, TextInput, Viewer, modal_field,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct ActionColumnContract {
    rows: Arc<Mutex<Vec<Value>>>,
    denied_actions: Arc<Mutex<BTreeSet<(String, u64)>>>,
    calls: Arc<Mutex<Vec<(String, u64, Value)>>>,
}

impl ActionColumnContract {
    fn seed() -> Self {
        Self::with_rows(vec![
            json!({
                "id": 1, "enabled": true, "allow_funds": false,
                "is_default": true, "status": "active", "reason": "初始"
            }),
            json!({
                "id": 2, "enabled": false, "allow_funds": true,
                "is_default": false, "status": "paused", "reason": ""
            }),
        ])
    }

    fn with_rows(rows: Vec<Value>) -> Self {
        Self {
            rows: Arc::new(Mutex::new(rows)),
            denied_actions: Arc::new(Mutex::new(BTreeSet::new())),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn deny(&self, action: &str, id: u64) {
        self.denied_actions
            .lock()
            .unwrap()
            .insert((action.to_owned(), id));
    }

    fn take_calls(&self) -> Vec<(String, u64, Value)> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl ResourceContract for ActionColumnContract {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Service".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/svc")
    }

    fn actions(&self) -> Vec<ResourceAction> {
        let reason_modal = Modal::make("调整状态")
            .fill_from_record()
            .schema(Schema::new().component(TextInput::make("reason").required()));
        vec![
            ResourceAction::new("toggle_enabled", ActionScope::Record)
                .configure(|a| a.label("切换启用")),
            ResourceAction::new("toggle_funds", ActionScope::Record)
                .configure(|a| a.modal(reason_modal).label("资金开关")),
            ResourceAction::new("set_default", ActionScope::Record)
                .configure(|a| a.label("设为默认")),
            ResourceAction::new("set_status", ActionScope::Record)
                .value_field("status")
                .configure(|a| a.label("更新状态")),
            ResourceAction::new("resume_only", ActionScope::Record)
                .when_field_in("status", ["pending", "paused"])
                .also_in_row_actions()
                .configure(|a| a.label("恢复服务")),
        ]
    }

    fn should_show_view_row_action() -> bool {
        true
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(
                ActionToggleColumn::make("enabled")
                    .action("toggle_enabled")
                    .confirm_off("确认停用服务？")
                    .on_label("启用")
                    .off_label("停用"),
            )
            .column(ActionToggleColumn::make("allow_funds").action("toggle_funds"))
            .column(
                ActionToggleColumn::make("is_default")
                    .action("set_default")
                    .disabled_when_on(),
            )
            .column(
                ActionSelectColumn::make("status")
                    .options([
                        SelectOption::new("active", "运行中"),
                        SelectOption::new("paused", "已暂停"),
                        SelectOption::new("pending", "待审核"),
                    ])
                    .colors([
                        ("active", Color::Success),
                        ("paused", Color::Warning),
                        ("pending", Color::Gray),
                    ])
                    .action("set_status"),
            )
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("status"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(id.is_none_or(|id| {
            !self
                .denied_actions
                .lock()
                .unwrap()
                .contains(&(action.to_owned(), *id))
        }))
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        let records = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|row| {
                let id = row.get("id").and_then(Value::as_u64).unwrap_or_default();
                Record::new(id.to_string(), row.clone())
            })
            .collect::<Vec<_>>();
        Ok(RecordPage::new(records))
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(*id))
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing"))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(99)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, id: &u64) -> Result<(), ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .retain(|row| row.get("id").and_then(Value::as_u64) != Some(*id));
        Ok(())
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            return Ok(());
        };
        if action == "toggle_funds" && data.get("reason").and_then(Value::as_str) == Some("reject")
        {
            return Err(ResourceError::validation("reason", "原因不合规"));
        }
        self.calls
            .lock()
            .unwrap()
            .push((action.to_owned(), *id, data.clone()));
        let mut rows = self.rows.lock().unwrap();
        if let Some(row) = rows
            .iter_mut()
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(*id))
        {
            match action {
                "toggle_enabled" => {
                    let cur = row.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                    row["enabled"] = Value::Bool(!cur);
                }
                "toggle_funds" => {
                    let cur = row
                        .get("allow_funds")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    row["allow_funds"] = Value::Bool(!cur);
                }
                "set_default" => {
                    for entry in rows.iter_mut() {
                        let is_target = entry.get("id").and_then(Value::as_u64) == Some(*id);
                        entry["is_default"] = Value::Bool(is_target);
                    }
                }
                "set_status" => {
                    if let Some(next) = data.get("status").and_then(Value::as_str) {
                        row["status"] = Value::String(next.to_owned());
                    }
                }
                "resume_only" => row["status"] = Value::String("active".to_owned()),
                _ => {}
            }
        }
        Ok(())
    }
}

#[tokio::test]
async fn action_columns_fly_end_to_end_toggle_select_modal_and_slots() {
    let contract = ActionColumnContract::seed();
    contract.deny("set_status", 2);
    let runtime = LivecellRuntime::default();
    let list_contract = contract.clone();
    runtime
        .page("/svc", move || ListPage::make(list_contract.clone()))
        .unwrap();
    let view_contract = contract.clone();
    runtime
        .page("/svc/{id}", move || ViewPage::make(view_contract.clone()))
        .unwrap();

    let mut page = runtime.test("/svc", Viewer::anonymous()).await.unwrap();
    // 没有只读列承载整行链接，进详情走行尾的「查看」。
    page.assert_see("href=\"/svc/1")
        .assert_dont_see("data-kxed-row-link=\"\"");
    // 多开关同行唯一键互不冲突，is_default=true 行自动禁用，已启用方向带确认框。
    page.assert_see("action-toggle:enabled:$resource.action.toggle_enabled:1")
        .assert_see("action-toggle:allow_funds:$resource.action.toggle_funds:1")
        .assert_see("action-toggle:is_default:set_default:1")
        .assert_see("action-toggle:is_default:$resource.action.set_default:2")
        .assert_see("确认停用服务？");
    let row1_default_btn = page
        .html()
        .split("<button ")
        .find(|tag| tag.contains("aria-label=\"Is default: "))
        .expect("is_default row 1 switch");
    assert!(row1_default_btn.contains("disabled"));

    // 列认领动作已从行尾 RowActions 释放，仅保留未认领/显式保留的动作；详情页头仍保留全量动作。
    let row_section = page
        .html()
        .split("kxed-table-row-actions")
        .nth(1)
        .expect("row actions");
    assert!(!row_section.contains("切换启用"));
    assert!(!row_section.contains("更新状态"));
    let view = runtime.test("/svc/1", Viewer::anonymous()).await.unwrap();
    view.assert_see("切换启用");

    // when_field_in 在列表渲染与服务端校验同步生效：行1为 active 不可执行 resume_only，行2为 paused 可执行。
    let denied = page
        .call("$resource.action.resume_only", [json!("1")])
        .await
        .unwrap();
    assert!(denied.error.is_none());
    assert!(contract.take_calls().is_empty());

    // ModalTrigger 开关：服务端字段错误回绑到 modal_field(key, "reason")，有效原因更新成功。
    let modal_key = ResourceAction::new("toggle_funds", ActionScope::Record).key(Some("1"));
    let reason_field = format!("field:{}", modal_field(&modal_key, "reason"));
    let bad = page
        .set(&reason_field, "reject")
        .call("$resource.action.toggle_funds", [json!("1")])
        .await
        .unwrap();
    let expected_err_key = modal_field(&modal_key, "reason");
    assert!(bad.effects.iter().any(|e| matches!(
        e, Effect::Validation { errors } if errors.get(&expected_err_key).is_some()
    )));
    let good = page
        .set(&reason_field, "ops")
        .call("$resource.action.toggle_funds", [json!("1")])
        .await
        .unwrap();
    assert!(good.error.is_none());
    assert_eq!(contract.take_calls().len(), 1);

    // ActionSelectColumn 单动作模式把 [row_key, value] 注入 data["status"]，无权行 2 降级只读徽章且直接调用拒绝。
    page.assert_see("kxed-action-select-badge kxed-color-warning");
    let denied_select = page
        .call("$resource.action.set_status", [json!("2"), json!("active")])
        .await
        .unwrap();
    assert!(denied_select.error.is_none());
    assert!(contract.take_calls().is_empty());

    let select = page
        .call("$resource.action.set_status", [json!("1"), json!("paused")])
        .await
        .unwrap();
    assert!(select.error.is_none());
    let calls = contract.take_calls();
    assert_eq!(calls[0].0, "set_status");
    assert_eq!(calls[0].2.get("status"), Some(&json!("paused")));
}

#[tokio::test]
async fn embedded_relations_isolate_action_and_delete_namespaces_across_tabs() {
    let primary = ActionColumnContract::with_rows(vec![json!({
        "id": 1, "enabled": true, "allow_funds": false, "is_default": false, "status": "active", "reason": "a"
    })]);
    let secondary = ActionColumnContract::with_rows(vec![json!({
        "id": 1, "enabled": false, "allow_funds": false, "is_default": false, "status": "paused", "reason": "b"
    })]);
    let parent = ActionColumnContract::seed();
    let runtime = LivecellRuntime::default();
    let (p, a, b) = (parent.clone(), primary.clone(), secondary.clone());
    runtime
        .page("/host/{id}", move || {
            ViewPage::make(p.clone())
                .relation(EmbeddedRelation::new("rel-a", "Rel A", {
                    let a = a.clone();
                    move |_: u64| a.clone()
                }))
                .relation(EmbeddedRelation::new("rel-b", "Rel B", {
                    let b = b.clone();
                    move |_: u64| b.clone()
                }))
        })
        .unwrap();

    let mut page = runtime.test("/host/1", Viewer::anonymous()).await.unwrap();
    page.assert_see("fly_action:rel-a:toggle_enabled")
        .assert_see("fly_delete:rel-a")
        .assert_see("?relation=rel-a");

    // 调用命名空间动作仅命中当前激活子表，不影响父记录或另一标签页。
    let reply = page
        .call("fly_action:rel-a:toggle_enabled", [json!("1")])
        .await
        .unwrap();
    assert!(reply.error.is_none());
    assert_eq!(primary.take_calls().len(), 1);
    assert!(secondary.take_calls().is_empty());
    assert!(parent.take_calls().is_empty());
}
