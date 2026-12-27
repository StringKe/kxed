use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::{
    ACTION_DELETE, ACTION_SAVE, ActionScope, CreatePage, EditPage, ListPage, ResourceAccess,
    ResourceAction, ResourceContract, ResourceError, ResourceErrorKind, ResourceReply,
    ResourceRoutes,
};
use crate::live::{
    ComponentFuture, LiveError, LiveResult, ProcedureInfo, ProcedureRunner, ResourceMutation,
};
use crate::sdui::{LivecellRuntime, Record, RecordPage, Schema, TableQuery, TextInput, Viewer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct RecordedMutations {
    items: Arc<Mutex<Vec<ResourceMutation>>>,
}

impl RecordedMutations {
    fn install(runtime: &LivecellRuntime) -> Self {
        let recorded = Self::default();
        assert!(runtime.set_procedure_runner(Arc::new(recorded.clone())));
        recorded
    }

    fn take(&self) -> Vec<ResourceMutation> {
        std::mem::take(&mut *self.items.lock().unwrap())
    }
}

impl ProcedureRunner for RecordedMutations {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn describe(&self, _: &str) -> Option<ProcedureInfo> {
        None
    }

    fn resource_mutated<'a>(
        &'a self,
        _: &'a Viewer,
        mutation: ResourceMutation,
    ) -> ComponentFuture<'a, ()> {
        self.items.lock().unwrap().push(mutation);
        Box::pin(async {})
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SecretItem {
    id: u64,
    name: String,
    api_secret: String,
}

#[derive(Clone)]
struct AuditedItems {
    rows: Arc<Mutex<Vec<SecretItem>>>,
    fail_update: Arc<Mutex<bool>>,
}

impl AuditedItems {
    fn seed() -> Self {
        Self {
            rows: Arc::new(Mutex::new(vec![SecretItem {
                id: 1,
                name: "alpha".to_owned(),
                api_secret: "s3cr3t".to_owned(),
            }])),
            fail_update: Arc::new(Mutex::new(false)),
        }
    }
}

impl ResourceContract for AuditedItems {
    type Record = SecretItem;
    type Id = u64;

    fn label() -> String {
        "Item".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("items")
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("name").required())
            .component(TextInput::make("api_secret"))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("rotate", ActionScope::Record).also_bulk(),
            ResourceAction::new("deploy", ActionScope::Record)
                .configure(|a| {
                    a.modal_schema(Schema::new().component(TextInput::make("api_secret")))
                })
                .with_preview(),
        ]
    }

    fn access(&self, _viewer: &Viewer, _id: Option<&u64>) -> impl ResourceReply<ResourceAccess> {
        async { Ok(ResourceAccess::all()) }
    }

    fn authorize_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _id: Option<&u64>,
    ) -> impl ResourceReply<bool> {
        async { Ok(true) }
    }

    fn list(&self, _viewer: &Viewer, _query: &TableQuery) -> impl ResourceReply<RecordPage> {
        let rows = self.rows.lock().unwrap().clone();
        async move {
            let records = rows
                .into_iter()
                .map(|item| Record::new(item.id.to_string(), serde_json::to_value(item).unwrap()));
            Ok(RecordPage::new(records))
        }
    }

    fn find(&self, _viewer: &Viewer, id: &u64) -> impl ResourceReply<SecretItem> {
        let found = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.id == *id)
            .cloned();
        async move { found.ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound)) }
    }

    fn create(&self, _viewer: &Viewer, data: &Value) -> impl ResourceReply<u64> {
        let mut rows = self.rows.lock().unwrap();
        let next = rows.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        rows.push(SecretItem {
            id: next,
            name: data["name"].as_str().unwrap_or_default().to_owned(),
            api_secret: data["api_secret"].as_str().unwrap_or_default().to_owned(),
        });
        async move { Ok(next) }
    }

    fn update(&self, _viewer: &Viewer, id: &u64, data: &Value) -> impl ResourceReply<()> {
        let should_fail = *self.fail_update.lock().unwrap();
        if should_fail {
            return futures_util::future::Either::Left(async {
                Err(ResourceError::operation(ResourceErrorKind::Failed))
            });
        }
        let mut rows = self.rows.lock().unwrap();
        if let Some(row) = rows.iter_mut().find(|r| r.id == *id) {
            if let Some(name) = data["name"].as_str() {
                row.name = name.to_owned();
            }
            if let Some(secret) = data["api_secret"].as_str() {
                row.api_secret = secret.to_owned();
            }
        }
        futures_util::future::Either::Right(async { Ok(()) })
    }

    fn delete(&self, _viewer: &Viewer, id: &u64) -> impl ResourceReply<()> {
        self.rows.lock().unwrap().retain(|r| r.id != *id);
        async { Ok(()) }
    }

    fn preview_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        _target: &crate::fly::ActionTarget<u64>,
        data: &Value,
    ) -> impl ResourceReply<Option<crate::fly::resource::OperationPreview>> {
        let skip = data["api_secret"].as_str() == Some("passthrough");
        let summary = format!("preview:{action}");
        async move {
            if skip {
                Ok(None)
            } else {
                Ok(Some(crate::fly::resource::OperationPreview::new(summary)))
            }
        }
    }

    fn run_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _target: &crate::fly::ActionTarget<u64>,
        _data: &Value,
    ) -> impl ResourceReply<()> {
        let should_fail = *self.fail_update.lock().unwrap();
        async move {
            if should_fail {
                Err(ResourceError::invalid("action failed"))
            } else {
                Ok(())
            }
        }
    }

    fn audit_entity() -> Option<&'static str> {
        Some("audited_items")
    }

    fn audit_payload(_operation: &str, data: &Value) -> Value {
        let mut cloned = data.clone();
        if let Value::Object(map) = &mut cloned
            && map.contains_key("api_secret")
        {
            map.insert("api_secret".to_owned(), json!("[REDACTED]"));
        }
        cloned
    }
}

fn audited_runtime(items: &AuditedItems) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let (a, b, c) = (items.clone(), items.clone(), items.clone());
    runtime
        .page("/items", move || ListPage::make(a.clone()))
        .unwrap();
    runtime
        .page("/items/create", move || CreatePage::make(b.clone()))
        .unwrap();
    runtime
        .page("/items/{id}/edit", move || EditPage::make(c.clone()))
        .unwrap();
    runtime
}

#[tokio::test]
async fn opt_in_resource_records_create_update_action_and_delete_with_redacted_payload() {
    let items = AuditedItems::seed();
    let runtime = audited_runtime(&items);
    let recorded = RecordedMutations::install(&runtime);
    let viewer = Viewer::authenticated("1");

    // create
    let mut create = runtime.test("/items/create", viewer.clone()).await.unwrap();
    create.set("field:name", json!("beta"));
    create.set("field:api_secret", json!("top-secret"));
    create.call(ACTION_SAVE, []).await.unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].entity, "audited_items");
    assert_eq!(mutations[0].operation, "create");
    assert_eq!(mutations[0].subject_ids, vec!["2"]);
    assert_eq!(mutations[0].payload["name"], json!("beta"));
    assert_eq!(mutations[0].payload["api_secret"], json!("[REDACTED]"));

    // update (failed update must not record)
    *items.fail_update.lock().unwrap() = true;
    let mut edit = runtime.test("/items/1/edit", viewer.clone()).await.unwrap();
    edit.set("field:name", json!("alpha-v2"));
    edit.call(ACTION_SAVE, []).await.unwrap();
    assert!(recorded.take().is_empty(), "failed update must not audit");

    // update (succeeded)
    *items.fail_update.lock().unwrap() = false;
    edit.call(ACTION_SAVE, []).await.unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].operation, "update");
    assert_eq!(mutations[0].subject_ids, vec!["1"]);
    assert_eq!(mutations[0].payload["api_secret"], json!("[REDACTED]"));

    // run_action + delete on list page
    let mut list = runtime.test("/items", viewer.clone()).await.unwrap();
    list.call("$resource.action.rotate", [json!("1")])
        .await
        .unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].operation, "rotate");
    assert_eq!(mutations[0].subject_ids, vec!["1"]);

    list.call(ACTION_DELETE, [json!("1")]).await.unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].operation, "delete");
    assert_eq!(mutations[0].subject_ids, vec!["1"]);
}

#[tokio::test]
async fn non_opt_in_resource_does_not_record_mutations() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let recorded = RecordedMutations::install(&runtime);
    let mut list = runtime
        .test("/notes", Viewer::authenticated("1"))
        .await
        .unwrap();
    list.call(ACTION_DELETE, [json!("1")]).await.unwrap();
    assert!(
        recorded.take().is_empty(),
        "resources without audit_entity() must not auto-audit"
    );
}

#[tokio::test]
async fn preview_action_records_auto_audit_on_confirm_and_passthrough() {
    let items = AuditedItems::seed();
    let runtime = audited_runtime(&items);
    let recorded = RecordedMutations::install(&runtime);
    let viewer = Viewer::authenticated("1");
    let mut list = runtime.test("/items", viewer).await.unwrap();

    let key = "$resource.action.deploy:1";
    let open_field = format!("field:{}", crate::sdui::actions::modal_open_field(key));
    let secret_field = format!("field:{}", crate::sdui::modal_field(key, "api_secret"));

    // Step 1 预览阶段不写审计
    list.set(&open_field, true).sync().await.unwrap();
    list.set(&secret_field, "top-secret").sync().await.unwrap();
    list.call("$resource.action.deploy.preview", [json!("1")])
        .await
        .unwrap();
    assert!(
        recorded.take().is_empty(),
        "preview step must not emit audit mutation"
    );

    // Step 2 执行失败不写审计
    *items.fail_update.lock().unwrap() = true;
    list.call("$resource.action.deploy", [json!("1")])
        .await
        .unwrap();
    assert!(
        recorded.take().is_empty(),
        "failed confirmed preview action must not emit audit mutation"
    );

    // Step 2 确认成功写自动审计（含脱敏载荷）
    *items.fail_update.lock().unwrap() = false;
    list.call("$resource.action.deploy", [json!("1")])
        .await
        .unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].entity, "audited_items");
    assert_eq!(mutations[0].operation, "deploy");
    assert_eq!(mutations[0].subject_ids, vec!["1"]);
    assert_eq!(mutations[0].payload["api_secret"], json!("[REDACTED]"));

    // preview_action 返回 None 时仍须经确认：第 1 步零写不写审计，第 2 步确认后执行并写自动审计
    list.set(&open_field, true).sync().await.unwrap();
    list.set(&secret_field, "passthrough").sync().await.unwrap();
    list.call("$resource.action.deploy.preview", [json!("1")])
        .await
        .unwrap();
    assert!(
        recorded.take().is_empty(),
        "preview returning None must not write or emit audit before confirmation"
    );
    assert!(list.html().contains("data-kxed-preview-pending=\"true\""));
    list.call("$resource.action.deploy", [json!("1")])
        .await
        .unwrap();
    let mutations = recorded.take();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].operation, "deploy");
    assert_eq!(mutations[0].subject_ids, vec!["1"]);
}

#[tokio::test]
async fn also_bulk_action_records_single_batched_mutation_for_all_succeeded_ids() {
    let items = AuditedItems::seed();
    items.rows.lock().unwrap().push(SecretItem {
        id: 2,
        name: "beta".to_owned(),
        api_secret: "s2".to_owned(),
    });
    let runtime = audited_runtime(&items);
    let recorded = RecordedMutations::install(&runtime);
    let mut list = runtime
        .test("/items", Viewer::authenticated("1"))
        .await
        .unwrap();

    list.set("field:$table.items.selected", json!(["1", "2"]))
        .sync()
        .await
        .unwrap();
    list.call("$resource.action.rotate", []).await.unwrap();

    let mutations = recorded.take();
    assert_eq!(
        mutations.len(),
        1,
        "bulk action must emit a single batched ResourceMutation"
    );
    assert_eq!(mutations[0].operation, "rotate");
    assert_eq!(mutations[0].subject_ids, vec!["1", "2"]);
}
