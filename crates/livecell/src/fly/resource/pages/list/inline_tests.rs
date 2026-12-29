use super::ListPage;
use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceOperation, ResourceProcedures,
};
use crate::sdui::{
    ColumnOption, ComponentFuture, LiveResult, LivecellRuntime, MemoryRecords, ProcedureInfo,
    ProcedureKind, ProcedureRunner, ProcedureUsage, RecordPage, RecordSource, Schema, SelectColumn,
    Table, TableQuery, TableState, TextInput, TextInputColumn, ToggleColumn, Viewer,
};
use serde_json::{Value, json};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

struct OpenPanel;
impl PanelAccess for OpenPanel {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[derive(Default)]
struct MockProcRunner {
    calls: Mutex<Vec<(String, Value)>>,
    admitted: Mutex<BTreeMap<String, BTreeSet<String>>>,
    unbound_admit: Mutex<BTreeSet<String>>,
    bound_names: Mutex<BTreeSet<String>>,
    rows: Mutex<Vec<Value>>,
}

impl MockProcRunner {
    fn with_rows(rows: Vec<Value>) -> Self {
        Self {
            rows: Mutex::new(rows),
            ..Default::default()
        }
    }
    fn allow_bound(&self, proc_name: &str, keys: impl IntoIterator<Item = &'static str>) {
        self.bound_names
            .lock()
            .unwrap()
            .insert(proc_name.to_owned());
        self.admitted.lock().unwrap().insert(
            proc_name.to_owned(),
            keys.into_iter().map(str::to_owned).collect(),
        );
    }
    fn allow_unbound(&self, proc_name: &str) {
        self.unbound_admit
            .lock()
            .unwrap()
            .insert(proc_name.to_owned());
    }
}

impl ProcedureRunner for MockProcRunner {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((name.to_owned(), input));
            match name {
                "items.list" => {
                    let data = self.rows.lock().unwrap().clone();
                    let total = data.len();
                    Ok(
                        json!({ "data": data, "meta": {"page": 1, "per_page": 25, "total": total, "last_page": 1} }),
                    )
                }
                _ => Ok(Value::Null),
            }
        })
    }
    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move {
            if self.bound_names.lock().unwrap().contains(name) {
                let allowed = self.admitted.lock().unwrap();
                let set = allowed.get(name);
                Ok(keys
                    .iter()
                    .map(|k| {
                        k.as_str()
                            .is_some_and(|key| set.is_some_and(|s| s.contains(key)))
                    })
                    .collect())
            } else {
                Ok(vec![
                    self.unbound_admit.lock().unwrap().contains(name);
                    keys.len().max(1)
                ])
            }
        })
    }
    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }
    fn describe(&self, name: &str) -> Option<ProcedureInfo> {
        let kind = match name {
            "items.list" => ProcedureKind::Query,
            "items.patch" | "items.toggle" | "items.set_status" | "items.reorder" => {
                ProcedureKind::Mutation
            }
            _ => return None,
        };
        Some(ProcedureInfo::new(
            kind,
            false,
            self.bound_names.lock().unwrap().contains(name),
        ))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct ProcedureItems;

impl ResourceContract for ProcedureItems {
    type Record = Value;
    type Id = u64;
    fn label() -> String {
        "ProcItem".to_owned()
    }
    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }
    fn should_show_view_row_action() -> bool {
        true
    }
    fn table(state: &TableState) -> Table {
        Table::make(state)
            .reorderable()
            .column(TextInputColumn::make("title").label("Title"))
            .column(ToggleColumn::make("active").run("items.toggle"))
            .column(SelectColumn::make("status").options([
                ColumnOption::new("open", "Open"),
                ColumnOption::new("closed", "Closed"),
            ]))
    }
    fn record_value(record: &Value) -> Value {
        record.clone()
    }
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .list("items.list")
                .patch("items.patch")
                .reorder("items.reorder")
                .inline_action("status", "items.set_status"),
        )
    }
}

#[test]
fn resource_procedures_collects_patch_reorder_and_inline_actions_in_uses() {
    let procs = ResourceProcedures::new()
        .list("items.list")
        .patch("items.patch")
        .reorder("items.reorder")
        .inline_action("status", "items.set_status")
        .inline_action("status", "items.set_status_v2");
    assert_eq!(procs.patch_procedure(), Some("items.patch"));
    assert_eq!(procs.reorder_procedure(), Some("items.reorder"));
    assert_eq!(
        procs.inline_action_procedure("status"),
        Some("items.set_status_v2")
    );
    assert_eq!(procs.inline_actions(), &[("status", "items.set_status_v2")]);
    let uses = procs.uses();
    assert!(uses.contains(&("items.patch", ProcedureUsage::Write)));
    assert!(uses.contains(&("items.reorder", ProcedureUsage::Write)));
    assert!(uses.contains(&("items.set_status_v2", ProcedureUsage::Write)));
    assert!(!uses.contains(&("items.set_status", ProcedureUsage::Write)));

    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(MockProcRunner::default())));
    Panel::new("admin", "/admin", Arc::new(OpenPanel))
        .resource(ProcedureItems)
        .register(&runtime)
        .expect("panel registration validates patch/reorder/inline_action procedures");
}

#[tokio::test]
async fn list_page_disables_unauthorized_cells_and_routes_patch_inline_action_and_reorder() {
    let runner = Arc::new(MockProcRunner::with_rows(vec![
        json!({"id": 1, "title": "Alpha", "active": true, "status": "open"}),
        json!({"id": 2, "title": "Beta", "active": false, "status": "open"}),
    ]));
    runner.allow_unbound("items.list");
    runner.allow_bound("items.patch", ["1"]);
    runner.allow_bound("items.toggle", ["1"]);
    runner.allow_bound("items.set_status", ["2"]);
    runner.allow_unbound("items.reorder");

    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime
        .page("/proc-items", || ListPage::make(ProcedureItems))
        .unwrap();

    let mut page = runtime
        .test("/proc-items", Viewer::authenticated("u1"))
        .await
        .unwrap();
    let html = crate::fly::strip_kx_anchors(page.html());
    let title_1 = html.find("$edit.title:1").expect("title:1");
    let title_2 = html.find("$edit.title:2").expect("title:2");
    assert!(!html[title_1..title_1 + 120].contains("disabled"), "{html}");
    assert!(html[title_2..title_2 + 120].contains("disabled"), "{html}");

    page.set("field:$table.procitem.$edit.active:1", false)
        .sync()
        .await
        .unwrap();
    assert_denied(
        page.set("field:$table.procitem.$edit.active:2", true)
            .sync()
            .await
            .unwrap(),
    );
    page.set("field:$table.procitem.$edit.title:1", "Alpha 2")
        .sync()
        .await
        .unwrap();
    page.set("field:$table.procitem.$edit.status:2", "closed")
        .sync()
        .await
        .unwrap();
    assert_denied(
        page.set("field:$table.procitem.$edit.status:1", "closed")
            .sync()
            .await
            .unwrap(),
    );

    let reordered = page
        .call("$table.procitem.$reorder", [json!(0), json!(1), json!("1")])
        .await
        .unwrap();
    assert!(
        format!("{reordered:?}").contains("Order updated")
            || format!("{reordered:?}").contains("已更新排序")
    );
    let calls = runner.calls.lock().unwrap().clone();
    assert!(calls.contains(&("items.toggle".into(), json!({"id": "1", "active": false}))));
    assert!(calls.contains(&("items.patch".into(), json!({"id": "1", "title": "Alpha 2"}))));
    assert!(calls.contains(&(
        "items.set_status".into(),
        json!({"id": "2", "status": "closed"})
    )));
    assert!(calls.contains(&("items.reorder".into(), json!({"ids": ["2", "1"]}))));
    assert!(
        !calls
            .iter()
            .any(|(n, v)| n == "items.toggle" && v["id"] == "2")
    );
    assert!(
        !calls
            .iter()
            .any(|(n, v)| n == "items.set_status" && v["id"] == "1")
    );
}

#[derive(Clone)]
struct ManualContractResource {
    rows: Arc<Mutex<Vec<Value>>>,
    access: Arc<Mutex<BTreeMap<u64, ResourceAccess>>>,
    action_allowed: Arc<Mutex<bool>>,
    reorderable: bool,
    inline_edits: Arc<Mutex<Vec<(u64, String, Value)>>>,
    action_calls: Arc<Mutex<Vec<(String, u64, Value)>>>,
    reorders: Arc<Mutex<Vec<Vec<u64>>>>,
}

impl ManualContractResource {
    fn seeded(reorderable: bool) -> Self {
        let mut access = BTreeMap::new();
        access.insert(1, ResourceAccess::all());
        access.insert(
            2,
            ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View),
        );
        Self {
            rows: Arc::new(Mutex::new(vec![
                json!({"id": 1, "name": "One", "flag": false}),
                json!({"id": 2, "name": "Two", "flag": false}),
            ])),
            access: Arc::new(Mutex::new(access)),
            action_allowed: Arc::new(Mutex::new(true)),
            reorderable,
            inline_edits: Arc::new(Mutex::new(Vec::new())),
            action_calls: Arc::new(Mutex::new(Vec::new())),
            reorders: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl ResourceContract for ManualContractResource {
    type Record = Value;
    type Id = u64;
    fn label() -> String {
        "Note".to_owned()
    }
    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }
    fn should_show_view_row_action() -> bool {
        true
    }
    fn table_for(&self, state: &TableState) -> Table {
        let table = Table::make(state)
            .column(TextInputColumn::make("name").label("Name"))
            .column(ToggleColumn::make("flag").inline_action("flip_flag"));
        if self.reorderable {
            table.reorderable()
        } else {
            table
        }
    }
    fn actions(&self) -> Vec<ResourceAction> {
        vec![ResourceAction::new("flip_flag", ActionScope::Record)]
    }
    fn record_value(record: &Value) -> Value {
        record.clone()
    }
    async fn access(&self, _: &Viewer, id: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(match id {
            Some(id) => self
                .access
                .lock()
                .unwrap()
                .get(id)
                .copied()
                .unwrap_or_else(ResourceAccess::none),
            None => ResourceAccess::all(),
        })
    }
    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("missing"))
    }
    async fn inline_edit(
        &self,
        _: &Viewer,
        id: &u64,
        col: &str,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.inline_edits
            .lock()
            .unwrap()
            .push((*id, col.to_owned(), data.clone()));
        Ok(())
    }
    async fn reorder(&self, _: &Viewer, ids: &[u64]) -> Result<(), ResourceError> {
        self.reorders.lock().unwrap().push(ids.to_vec());
        Ok(())
    }
    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(*self.action_allowed.lock().unwrap())
    }
    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        if let ActionTarget::Record(id) = target {
            self.action_calls
                .lock()
                .unwrap()
                .push((action.to_owned(), *id, data.clone()));
        }
        Ok(())
    }
}

fn assert_denied(reply: impl std::fmt::Debug) {
    assert!(format!("{reply:?}").contains("permission"));
}

#[tokio::test]
async fn contract_inline_edit_inline_action_and_reorder_enforce_auth_and_table_flag() {
    let non_reorder = ManualContractResource::seeded(false);
    let rt1 = LivecellRuntime::default();
    let res1 = non_reorder.clone();
    rt1.page("/notes", move || ListPage::make(res1.clone()))
        .unwrap();
    let mut p1 = rt1.test("/notes", Viewer::anonymous()).await.unwrap();
    let refused = p1
        .call("$table.note.$reorder", [json!(0), json!(1), json!("1")])
        .await
        .unwrap();
    assert!(format!("{refused:?}").contains("permission"));
    assert!(non_reorder.reorders.lock().unwrap().is_empty());

    let res = ManualContractResource::seeded(true);
    let rt2 = LivecellRuntime::default();
    let r2 = res.clone();
    rt2.page("/notes", move || ListPage::make(r2.clone()))
        .unwrap();
    let mut p2 = rt2.test("/notes", Viewer::anonymous()).await.unwrap();

    p2.set("field:$table.note.$edit.name:1", "One Prime")
        .sync()
        .await
        .unwrap();
    assert_eq!(
        res.inline_edits.lock().unwrap().as_slice(),
        &[(1, "name".to_owned(), json!({"name": "One Prime"}))]
    );

    p2.set("field:$table.note.$edit.flag:1", true)
        .sync()
        .await
        .unwrap();
    assert_eq!(
        res.action_calls.lock().unwrap().as_slice(),
        &[("flip_flag".to_owned(), 1, json!({"flag": true}))]
    );

    *res.action_allowed.lock().unwrap() = false;
    // 种子里这一行仍是 false（桩动作不落库），写 true 才是一次真实改动。
    assert_denied(
        p2.set("field:$table.note.$edit.flag:1", true)
            .sync()
            .await
            .unwrap(),
    );
    assert_eq!(res.action_calls.lock().unwrap().len(), 1);

    assert_denied(
        p2.call("$table.note.$reorder", [json!(0), json!(1), json!("1")])
            .await
            .unwrap(),
    );
    assert!(res.reorders.lock().unwrap().is_empty());

    res.access.lock().unwrap().insert(2, ResourceAccess::all());
    p2.call("$table.note.$reorder", [json!(0), json!(1), json!("1")])
        .await
        .unwrap();
    assert_eq!(res.reorders.lock().unwrap().as_slice(), &[vec![2, 1]]);
}
