//! P1-09：EditPage::save 清理 field_store、完整回填服务端记录，并在值变化时换 form_key、未变化时保留焦点、失败时保留草稿。

use crate::fly::resource::{
    ACTION_SAVE, EditPage, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::{
    Closure, Condition, LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Repeater, Schema,
    TableQuery, TextInput, Toggle, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct NormalizedOrders {
    row: Arc<Mutex<Value>>,
    fail_next: Arc<Mutex<Option<ResourceError>>>,
    fail_finds_remaining: Arc<Mutex<usize>>,
    saves: Arc<Mutex<Vec<Value>>>,
}

impl NormalizedOrders {
    fn new() -> Self {
        Self {
            row: Arc::new(Mutex::new(json!({
                "id": 1,
                "title": "INIT",
                "show_note": true,
                "note": "server-note",
                "summary": "v0",
                "lines": [
                    {"sku": "A"},
                    {"sku": "B"}
                ]
            }))),
            fail_next: Arc::new(Mutex::new(None)),
            fail_finds_remaining: Arc::new(Mutex::new(0)),
            saves: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn runtime(&self) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
        let resource = self.clone();
        runtime
            .page(Self::routes().edit_pattern(), move || {
                EditPage::make(resource.clone())
            })
            .expect("edit route");
        runtime
    }
}

impl ResourceContract for NormalizedOrders {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Order".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/normalized-orders")
    }

    fn form() -> Schema {
        Schema::new()
            .component(
                TextInput::make("title")
                    .trim()
                    .dehydrate_state_using(Closure::new(|ctx| {
                        Value::String(ctx.state().unwrap_or_default().trim().to_uppercase())
                    })),
            )
            .component(Toggle::make("show_note"))
            .component(
                TextInput::make("note").visible_when(Condition::field("show_note").checked()),
            )
            .component(TextInput::make("summary").readonly())
            .component(Repeater::make("lines").schema([TextInput::make("sku").trim()]))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![self.row.lock().unwrap().clone()];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        let mut remaining = self.fail_finds_remaining.lock().unwrap();
        if *remaining > 0 {
            *remaining -= 1;
            return Err(ResourceError::failed("Temporary read error"));
        }
        drop(remaining);
        let row = self.row.lock().unwrap().clone();
        if row["id"] == json!(*id) {
            Ok(row)
        } else {
            Err(ResourceError::not_found("missing"))
        }
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        if let Some(err) = self.fail_next.lock().unwrap().take() {
            return Err(err);
        }
        self.saves.lock().unwrap().push(data.clone());
        let mut row = self.row.lock().unwrap();
        let next_rev = self.saves.lock().unwrap().len();
        let mut updated = json!({
            "id": 1,
            "title": data["title"],
            "show_note": data["show_note"],
            "summary": format!("v{next_rev}"),
            "lines": data["lines"],
        });
        if let Some(note) = data.get("note") {
            updated["note"] = note.clone();
        }
        *row = updated;
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn edit_save_clears_field_store_refills_normalized_values_and_keeps_focus_when_unchanged() {
    for (input, stored) in [
        ("  trimmed live  ", "TRIMMED LIVE"),
        ("mixedCase", "MIXEDCASE"),
        ("  订单 a", "订单 A"),
        ("straße", "STRASSE"),
    ] {
        let orders = NormalizedOrders::new();
        let runtime = orders.runtime();
        let mut page = runtime
            .test("/normalized-orders/1/edit", Viewer::anonymous())
            .await
            .unwrap();
        page.assert_see("data-livecell-key=\"resource-form-0\"");

        // 脱水归一（trim + uppercase）后，表单 key 递增且页面回显归一值与服务端计算列。
        page.set("field:title", input);
        page.call(ACTION_SAVE, []).await.unwrap();
        page.assert_see(&format!("value=\"{stored}\""))
            .assert_dont_see(input)
            .assert_see("value=\"v1\"")
            .assert_see("data-livecell-key=\"resource-form-1\"");

        // 连续保存未触发归一变化时保留 form_key，避免普通输入丢失焦点。
        page.set("field:title", "STEADY");
        page.call(ACTION_SAVE, []).await.unwrap();
        page.assert_see("value=\"STEADY\"")
            .assert_see("value=\"v2\"")
            .assert_see("data-livecell-key=\"resource-form-1\"");
    }
}

#[tokio::test]
async fn edit_save_drops_hidden_dirty_draft_and_omitted_keys_before_reopening_field() {
    let orders = NormalizedOrders::new();
    let runtime = orders.runtime();
    let mut page = runtime
        .test("/normalized-orders/1/edit", Viewer::anonymous())
        .await
        .unwrap();

    // 隐藏前写入脏草稿再隐藏保存：服务端省略 note，重新打开后不得复活旧脏值。
    page.set("field:note", "stale-dirty-secret");
    page.set("field:show_note", false);
    page.call(ACTION_SAVE, []).await.unwrap();
    page.assert_dont_see("stale-dirty-secret")
        .assert_dont_see("server-note")
        .assert_see("data-livecell-key=\"resource-form-1\"");

    page.set("field:show_note", true);
    page.call(ACTION_SAVE, []).await.unwrap();
    page.assert_dont_see("stale-dirty-secret")
        .assert_dont_see("server-note");
}

#[tokio::test]
async fn edit_save_clears_repeater_refs_for_second_save_and_keeps_draft_on_failure() {
    let orders = NormalizedOrders::new();
    let runtime = orders.runtime();
    let mut page = runtime
        .test("/normalized-orders/1/edit", Viewer::anonymous())
        .await
        .unwrap();

    // 首次保存修改并重排 Repeater；二次保存不应因旧 $ref 失配。
    page.set("field:lines", json!([{"sku": " B "}, {"sku": "C"}]));
    page.call(ACTION_SAVE, []).await.unwrap();
    page.assert_see("value=\"B\"").assert_see("value=\"C\"");

    page.set("field:lines", json!([{"sku": "C"}, {"sku": "D"}]));
    page.call(ACTION_SAVE, []).await.unwrap();
    let saves = orders.saves.lock().unwrap().clone();
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[0]["lines"], json!([{"sku": "B"}, {"sku": "C"}]));
    assert_eq!(saves[1]["lines"], json!([{"sku": "C"}, {"sku": "D"}]));

    // 反例：保存失败时保留用户草稿且不替换 form_key。
    *orders.fail_next.lock().unwrap() = Some(ResourceError::conflict("Write blocked"));
    page.set("field:title", "Unsaved draft");
    page.call(ACTION_SAVE, []).await.unwrap();
    page.assert_see("Write blocked")
        .assert_see("Unsaved draft")
        .assert_see("data-livecell-key=\"resource-form-1\"");
}

#[tokio::test]
async fn edit_save_blocks_rewrites_and_offers_readonly_reload_across_repeated_find_failures() {
    let orders = NormalizedOrders::new();
    let runtime = orders.runtime();
    runtime.set_recovery_enabled(true);
    let mut page = runtime
        .test("/normalized-orders/1/edit", Viewer::anonymous())
        .await
        .unwrap();

    // 连续两次 find() 失败：update() 仅写入一次、不发 navigate、清空已提交草稿并切入受保护只读刷新态。
    *orders.fail_finds_remaining.lock().unwrap() = 2;
    let reply = page
        .set("field:title", "  persisted once  ")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(orders.saves.lock().unwrap().len(), 1);
    assert!(
        !reply
            .effects
            .iter()
            .any(|effect| matches!(effect, crate::sdui::Effect::Navigate { .. }))
    );
    page.assert_see("Changes were saved, but the updated record could not be loaded")
        .assert_see("$resource.reload")
        .assert_dont_see("data-livecell-unsaved")
        .assert_dont_see("persisted once");

    // 再次触发 $resource.save 必须被阻止，绝不二次写入。
    page.call(ACTION_SAVE, []).await.unwrap();
    assert_eq!(orders.saves.lock().unwrap().len(), 1);

    // 第 1 次显式只读刷新仍遇 find() 失败：保持受保护态且 update 次数仍为 1。
    page.call("$resource.reload", []).await.unwrap();
    assert_eq!(orders.saves.lock().unwrap().len(), 1);
    page.assert_see("Changes were saved, but the updated record could not be loaded");

    // find() 恢复后再次点击只读刷新：载入最新记录并恢复可编辑态，update 次数恒为 1。
    page.call("$resource.reload", []).await.unwrap();
    assert_eq!(orders.saves.lock().unwrap().len(), 1);
    page.assert_see("value=\"PERSISTED ONCE\"")
        .assert_see("value=\"v1\"")
        .assert_dont_see("could not be loaded");
}
