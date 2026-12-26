use crate::fly::panel::{Panel, PanelAccess, PanelDefaults};
use crate::fly::resource::{
    ACTION_SAVE, ActionScope, ActionTarget, EmbeddedRelation, ResourceAccess, ResourceAction,
    ResourceContract, ResourceError,
};
use crate::sdui::table::{SortDirection, TableDensity, TableQuery, TableSort, TableState};
use crate::sdui::{
    Action, LivecellRuntime, Modal, Record, RecordPage, Schema, Table, TextColumn, TextInput,
    Viewer, modal_field,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[derive(Clone, Default)]
struct WiredResource {
    queries: Arc<Mutex<Vec<TableQuery>>>,
    created: Arc<Mutex<Vec<Value>>>,
    updated: Arc<Mutex<Vec<Value>>>,
    actions: Arc<Mutex<Vec<Value>>>,
}

impl ResourceContract for WiredResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Order".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title").label("标题"))
            .component(TextInput::make("created_by").label("创建人"))
            .component(TextInput::make("create_only").label("仅新建字段"))
            .component(TextInput::make("edit_only").label("仅编辑字段"))
    }

    fn form_for(&self, scope: crate::fly::FormScope) -> Schema {
        match scope {
            crate::fly::FormScope::Create => Schema::new()
                .component(TextInput::make("title").label("标题"))
                .component(TextInput::make("created_by").label("创建人"))
                .component(TextInput::make("create_only").label("仅新建字段")),
            crate::fly::FormScope::Edit => Schema::new()
                .component(TextInput::make("title").label("标题"))
                .component(TextInput::make("edit_only").label("仅编辑字段")),
            _ => Self::form(),
        }
    }

    fn blank_form_for(&self, viewer: &Viewer) -> Value {
        json!({
            "created_by": viewer.subject().unwrap_or("guest"),
        })
    }

    fn embedded_relations(&self) -> Vec<EmbeddedRelation<u64>> {
        vec![EmbeddedRelation::new("items", "订单明细", |parent_id| {
            ChildItems { parent_id }
        })]
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("标题").sortable())
            .column(TextColumn::make("created_at").label("创建时间").sortable())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("tag", ActionScope::Page).configure(|a: Action| {
                a.modal(Modal::make("Tag").schema(Schema::new().component(TextInput::make("note"))))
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
        self.queries.lock().unwrap().push(query.clone());
        Ok(RecordPage::new(vec![Record::new(
            "1",
            json!({"id": 1, "title": "First", "created_at": "2026-01-01"}),
        )]))
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "title": "First", "edit_only": "v1"}))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.created.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        self.updated.lock().unwrap().push(data.clone());
        Ok(())
    }

    async fn run_action(
        &self,
        _: &Viewer,
        _: &str,
        _: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.actions.lock().unwrap().push(data.clone());
        Ok(())
    }
}

#[derive(Clone)]
struct ChildItems {
    parent_id: u64,
}

impl ResourceContract for ChildItems {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Item".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("sku"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(vec![Record::new(
            "10",
            json!({"id": 10, "sku": format!("SKU-{}", self.parent_id)}),
        )]))
    }
}

#[derive(Clone, Default)]
struct ExplicitDefaultsResource {
    queries: Arc<Mutex<Vec<TableQuery>>>,
}

impl ResourceContract for ExplicitDefaultsResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Explicit".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .with_per_page(10)
            .with_density(TableDensity::Large)
            .with_sort(TableSort::ascending("title"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.queries.lock().unwrap().push(query.clone());
        Ok(RecordPage::new(Vec::new()))
    }
}

#[tokio::test]
async fn panel_defaults_wire_list_and_trim_create_edit_and_action_submissions() {
    let runtime = LivecellRuntime::default();
    let res = WiredResource::default();
    let explicit = ExplicitDefaultsResource::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .defaults(
            PanelDefaults::new()
                .compact_tables()
                .per_page(50)
                .default_sort_desc("created_at")
                .trim_text_inputs(),
        )
        .resource(res.clone())
        .resource(explicit.clone())
        .register(&runtime)
        .expect("register panel");

    let alice = Viewer::authenticated("alice");

    // 1. ListPage 自动读取 PanelDefaults（per_page/density/default_sort）
    let mut list = runtime
        .test("/admin/order", alice.clone())
        .await
        .expect("mount list");
    let q = res.queries.lock().unwrap().last().cloned().expect("query");
    assert_eq!(q.per_page(), 50);
    assert_eq!(q.density(), Some(TableDensity::Small));
    assert_eq!(
        q.sort(),
        Some(&TableSort::new("created_at", SortDirection::Descending))
    );

    // 显式页面配置不被 PanelDefaults 覆盖
    let _ = runtime
        .test("/admin/explicit", alice.clone())
        .await
        .expect("mount explicit");
    let eq = explicit
        .queries
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("explicit query");
    assert_eq!(eq.per_page(), 10);
    assert_eq!(eq.density(), Some(TableDensity::Large));
    assert_eq!(
        eq.sort(),
        Some(&TableSort::new("title", SortDirection::Ascending))
    );

    // 2. ActionState 提交自动 trim
    let tag_action = ResourceAction::new("tag", ActionScope::Page);
    let action_key = tag_action.key(None);
    list.set(
        format!("field:{}", modal_field(&action_key, "note")),
        json!("  vip-tag  "),
    )
    .call(&tag_action.method(), vec![])
    .await
    .expect("run page action");
    assert_eq!(
        res.actions.lock().unwrap().as_slice(),
        &[json!({"note": "vip-tag"})]
    );

    // 3. CreatePage 使用 blank_form_for(viewer) + create_form() 并自动 trim
    let mut create = runtime
        .test("/admin/order/create", alice.clone())
        .await
        .expect("mount create");
    let create_html = create.html().to_owned();
    assert!(create_html.contains("仅新建字段"), "{create_html}");
    assert!(!create_html.contains("仅编辑字段"), "{create_html}");
    assert!(create_html.contains("value=\"alice\""), "{create_html}");
    create
        .set("field:title", json!("  New Order  "))
        .call(ACTION_SAVE, vec![])
        .await
        .expect("save create");
    let created = res.created.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["title"], json!("New Order"));
    assert_eq!(created[0]["created_by"], json!("alice"));

    // 4. EditPage 使用 edit_form() 并自动 trim
    let mut edit = runtime
        .test("/admin/order/1/edit", alice.clone())
        .await
        .expect("mount edit");
    let edit_html = edit.html().to_owned();
    assert!(edit_html.contains("仅编辑字段"), "{edit_html}");
    assert!(!edit_html.contains("仅新建字段"), "{edit_html}");
    edit.set("field:title", json!("  Updated Order  "))
        .call(ACTION_SAVE, vec![])
        .await
        .expect("save edit");
    let updated = res.updated.lock().unwrap().clone();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["title"], json!("Updated Order"));

    // 5. ViewPage 自动挂载 embedded_relations()
    let view = runtime
        .test("/admin/order/1", alice)
        .await
        .expect("mount view");
    let view_html = view.html().to_owned();
    assert!(view_html.contains("订单明细"), "{view_html}");
    assert!(view_html.contains("SKU-1"), "{view_html}");
}
