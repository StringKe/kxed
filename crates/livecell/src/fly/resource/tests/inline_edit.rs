//! P2-05：Fly ListPage 对 `ResourceContract::table` 可编辑列接入 `Table::edit` 行内写回、授权与非法值拦截。

use super::derived::morphed;
use crate::fly::resource::{
    ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourceRoutes,
};
use crate::sdui::{
    ColumnOption, LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Schema, SelectColumn,
    Table, TableQuery, TableState, TextColumn, TextInput, TextInputColumn, ToggleColumn, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct EditableOrders {
    rows: Arc<Mutex<Vec<Value>>>,
    access: Arc<Mutex<ResourceAccess>>,
    updates: Arc<Mutex<Vec<(u64, Value)>>>,
    fail_next: Arc<Mutex<Option<ResourceError>>>,
    omit_list_version: Arc<Mutex<bool>>,
}

impl EditableOrders {
    fn seeded() -> Self {
        Self {
            rows: Arc::new(Mutex::new(vec![json!({
                "id": 1,
                "title": "Order A",
                "profile": {"name": "Alice"},
                "active": true,
                "status": "open",
                "version": 0
            })])),
            access: Arc::new(Mutex::new(ResourceAccess::all())),
            updates: Arc::new(Mutex::new(Vec::new())),
            fail_next: Arc::new(Mutex::new(None)),
            omit_list_version: Arc::new(Mutex::new(false)),
        }
    }

    fn runtime(&self) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
        let resource = self.clone();
        runtime
            .page(Self::routes().index_pattern(), move || {
                ListPage::make(resource.clone())
            })
            .expect("list route");
        runtime
    }
}

impl ResourceContract for EditableOrders {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Order".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/editable-orders")
    }

    fn version_field() -> Option<&'static str> {
        Some("version")
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title").trim())
            .component(TextInput::make("profile.name").trim())
            .component(TextInput::make("code").readonly())
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title"))
            .column(TextInputColumn::make("profile.name").label("Owner"))
            .column(TextInputColumn::make("code").label("Code"))
            .column(ToggleColumn::make("active").label("Active"))
            .column(SelectColumn::make("status").label("Status").options([
                ColumnOption::new("open", "Open"),
                ColumnOption::new("closed", "Closed"),
            ]))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(*self.access.lock().unwrap())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let omit_version = *self.omit_list_version.lock().unwrap();
        let rows: Vec<Value> = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .cloned()
            .map(|mut row| {
                if omit_version {
                    if let Some(map) = row.as_object_mut() {
                        map.remove("version");
                    }
                }
                row
            })
            .collect();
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
        Ok(2)
    }

    async fn update(&self, _: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        if let Some(error) = self.fail_next.lock().unwrap().take() {
            return Err(error);
        }
        let mut rows = self.rows.lock().unwrap();
        let Some(row) = rows
            .iter_mut()
            .find(|row| Self::record_id(row) == *id)
            .and_then(Value::as_object_mut)
        else {
            return Err(ResourceError::not_found("missing"));
        };
        if data.get("version") != row.get("version") {
            return Err(ResourceError::version_conflict());
        }
        self.updates.lock().unwrap().push((*id, data.clone()));
        if let Some(fields) = data.as_object() {
            for (key, value) in fields {
                if key != "version" {
                    row.insert(key.clone(), value.clone());
                }
            }
        }
        let next = row["version"].as_i64().unwrap_or(0) + 1;
        row.insert("version".to_owned(), json!(next));
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn list_page_persists_inline_edits_and_rejects_unauthorized_or_invalid_values() {
    let orders = EditableOrders::seeded();
    let runtime = orders.runtime();
    runtime.set_recovery_enabled(true);
    let mut page = runtime
        .test("/editable-orders", Viewer::anonymous())
        .await
        .unwrap();

    // 正常路径：经真实 Update 事件（field:$table.<t>.$edit.<col>:<key>）写回 DB 与 DOM 回显，并携带乐观锁版本号。
    let toggled = page
        .set("field:$table.editable-orders.$edit.active:1", false)
        .sync()
        .await
        .unwrap();
    assert!(morphed(toggled, "Order saved"));
    assert!(
        !page.html().contains("aria-checked=\"true\""),
        "{}",
        page.html()
    );

    let selected = page
        .set("field:$table.editable-orders.$edit.status:1", "closed")
        .sync()
        .await
        .unwrap();
    assert!(morphed(selected, "Order saved"));
    assert!(page.html().contains("value=\"closed\""), "{}", page.html());
    assert_eq!(
        *orders.updates.lock().unwrap(),
        vec![
            (1, json!({"active": false, "version": 0})),
            (1, json!({"status": "closed", "version": 1})),
        ]
    );

    // 选回同一个值不写库：不调 update、不提示「已保存」。
    let same = page
        .set("field:$table.editable-orders.$edit.status:1", "closed")
        .sync()
        .await
        .unwrap();
    assert!(!morphed(same, "Order saved"));
    assert_eq!(orders.updates.lock().unwrap().len(), 2);

    // 反例 1：非法选项被 Table::edit 拒绝，提示无效且不调用 update，DOM 保持已持久化值。
    let invalid = page
        .set("field:$table.editable-orders.$edit.status:1", "hacked")
        .sync()
        .await
        .unwrap();
    assert!(morphed(invalid, "cannot be processed"));
    assert_eq!(orders.updates.lock().unwrap().len(), 2);
    assert!(page.html().contains("value=\"closed\""), "{}", page.html());

    // 反例 2：无 Update 权限时拒绝写回，DB 与 DOM 不变。
    *orders.access.lock().unwrap() = ResourceAccess::none().allow(ResourceOperation::List);
    let denied = page
        .set("field:$table.editable-orders.$edit.active:1", true)
        .sync()
        .await
        .unwrap();
    assert!(morphed(denied, "do not have permission"));
    assert_eq!(orders.updates.lock().unwrap().len(), 2);

    // 反例 3：服务端写入失败时提示错误并重读列表回滚界面状态。
    *orders.access.lock().unwrap() = ResourceAccess::all();
    *orders.fail_next.lock().unwrap() = Some(ResourceError::conflict("Row locked"));
    let failed = page
        .set("field:$table.editable-orders.$edit.active:1", true)
        .sync()
        .await
        .unwrap();
    assert!(morphed(failed, "Row locked"));
    assert_eq!(orders.updates.lock().unwrap().len(), 2);

    // 重挂对照：换新 runtime 重挂后按 DB 持久化状态回显，不重放旧写回、不复活失败值。
    let replacement = orders.runtime();
    replacement.set_recovery_enabled(true);
    let remounted = page
        .remount_on(&replacement, "/editable-orders")
        .await
        .unwrap();
    assert!(
        remounted.html().contains("value=\"closed\""),
        "{}",
        remounted.html()
    );
    assert_eq!(orders.updates.lock().unwrap().len(), 2);

    // 嵌套路径 + 表单脱水（trim）在带版本基线的列表上正常写回。
    let trimmed = page
        .set(
            "field:$table.editable-orders.$edit.profile%2Ename:1",
            "  Ada  ",
        )
        .sync()
        .await
        .unwrap();
    assert!(morphed(trimmed, "Order saved"));
    assert_eq!(
        orders.updates.lock().unwrap().last(),
        Some(&(1, json!({"profile": {"name": "Ada"}, "version": 2})))
    );

    // 反例 4：form 内标为 readonly（被 Dehydrator 排除）的字段绝不回退原值绕过，直接拒绝且不调用 update。
    let before = orders.updates.lock().unwrap().len();
    let readonly_refused = page
        .set("field:$table.editable-orders.$edit.code:1", "TAMPERED")
        .sync()
        .await
        .unwrap();
    assert!(morphed(readonly_refused, "do not have permission"));
    assert_eq!(orders.updates.lock().unwrap().len(), before);
}

#[tokio::test]
async fn versioned_inline_edit_enforces_optimistic_lock_and_rejects_missing_version_projection() {
    let orders = EditableOrders::seeded();
    let runtime = orders.runtime();

    // 反例 A：用户 A 打开 v0 列表 -> 用户 B 将记录推至 v1 -> 用户 A 行内编辑被乐观锁拒绝、DB 保留 B 的写入。
    let mut user_a = runtime
        .test("/editable-orders", Viewer::anonymous())
        .await
        .unwrap();
    orders
        .update(
            &Viewer::anonymous(),
            &1,
            &json!({"status": "closed", "version": 0}),
        )
        .await
        .unwrap();
    let before = orders.updates.lock().unwrap().len();
    let stale = user_a
        .set("field:$table.editable-orders.$edit.active:1", false)
        .sync()
        .await
        .unwrap();
    assert!(morphed(stale, "changed or deleted by someone else"));
    assert_eq!(orders.updates.lock().unwrap().len(), before);
    let current = orders.find(&Viewer::anonymous(), &1).await.unwrap();
    assert_eq!(current["status"], json!("closed"));
    assert_eq!(current["active"], json!(true));
    assert_eq!(current["version"], json!(1));

    // 反例 B：列表投影缺失 version_field 时直接拒绝，绝不现查 find() 覆盖，update() 次数为 0。
    let missing_ver = EditableOrders::seeded();
    *missing_ver.omit_list_version.lock().unwrap() = true;
    let missing_rt = missing_ver.runtime();
    let mut no_ver_page = missing_rt
        .test("/editable-orders", Viewer::anonymous())
        .await
        .unwrap();
    let refused = no_ver_page
        .set("field:$table.editable-orders.$edit.active:1", false)
        .sync()
        .await
        .unwrap();
    assert!(morphed(refused, "changed or deleted by someone else"));
    assert_eq!(missing_ver.updates.lock().unwrap().len(), 0);
}
