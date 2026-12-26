//! 统一 OperationAction 跨入口端到端验收测试：
//! 验证同一份 OperationAction 在标准资源页（List/View/Edit/Create）、自定义页（FlyPage/FlyTable）
//! 与 Schema 嵌入槽位中复用，且单次提交只执行一次、撤权即拒、缺记录拒绝、两步预览与失败保留输入。

use crate::fly::{
    ActionTarget, CreatePage, EditPage, FlyPage, FlyTable, FormScope, ListPage, OperationAction,
    OperationPreview, PageBody, PageContract, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes, ViewPage,
};
use crate::sdui::{
    ComponentEvent, EventCtx, LivecellRuntime, MemoryRecords, Modal, MountCtx, PageLanguage,
    Record, RecordPage, Schema, Table, TableQuery, TableState, TextColumn, TextInput, Viewer,
    modal_field,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

#[derive(Clone, Default)]
struct Counters {
    auth: Arc<AtomicUsize>,
    handler: Arc<AtomicUsize>,
    preview: Arc<AtomicUsize>,
    host_run: Arc<AtomicUsize>,
    allow: Arc<AtomicBool>,
    fail_field: Arc<AtomicBool>,
}

impl Counters {
    fn allowing() -> Self {
        let c = Self::default();
        c.allow.store(true, SeqCst);
        c
    }

    fn record_action(&self) -> OperationAction<u64> {
        let auth = self.auth.clone();
        let handler = self.handler.clone();
        let allow = self.allow.clone();
        let fail_field = self.fail_field.clone();
        OperationAction::<u64>::record("check_item")
            .configure(|action| {
                action
                    .label("CheckItemButton")
                    .modal(Modal::make("Check Item").schema(
                        Schema::new().component(TextInput::make("note").label("Note").required()),
                    ))
            })
            .success_notification("Checked!")
            .authorize(move |ctx| {
                let auth = auth.clone();
                let allow = allow.clone();
                Box::pin(async move {
                    auth.fetch_add(1, SeqCst);
                    Ok(allow.load(SeqCst) && ctx.viewer().subject() == Some("alice"))
                })
            })
            .handler(move |ctx| {
                let handler = handler.clone();
                let fail_field = fail_field.clone();
                Box::pin(async move {
                    assert!(matches!(ctx.target(), ActionTarget::Record(1)));
                    if fail_field.load(SeqCst) {
                        return Err(ResourceError::invalid("bad note").on_field("note"));
                    }
                    handler.fetch_add(1, SeqCst);
                    Ok(())
                })
            })
    }

    fn preview_action(&self) -> OperationAction<u64> {
        let auth = self.auth.clone();
        let preview = self.preview.clone();
        let handler = self.handler.clone();
        let allow = self.allow.clone();
        OperationAction::<u64>::record("void_item")
            .configure(|action| {
                action
                    .label("VoidItem")
                    .modal(
                        Modal::make("Void Item").schema(
                            Schema::new()
                                .component(TextInput::make("reason").label("Reason").required()),
                        ),
                    )
            })
            .authorize(move |_| {
                let auth = auth.clone();
                let allow = allow.clone();
                Box::pin(async move {
                    auth.fetch_add(1, SeqCst);
                    Ok(allow.load(SeqCst))
                })
            })
            .preview(move |ctx| {
                let preview = preview.clone();
                Box::pin(async move {
                    preview.fetch_add(1, SeqCst);
                    let reason = ctx.data()["reason"].as_str().unwrap_or("");
                    Ok(OperationPreview::new(format!("Will void: {reason}"))
                        .affected_count(1)
                        .confirm_token("tok-void-42"))
                })
            })
            .handler(move |ctx| {
                let handler = handler.clone();
                Box::pin(async move {
                    assert_eq!(ctx.confirm_token(), Some("tok-void-42"));
                    handler.fetch_add(1, SeqCst);
                    Ok(())
                })
            })
    }

    fn bulk_action(&self) -> OperationAction<u64> {
        let handler = self.handler.clone();
        let allow = self.allow.clone();
        OperationAction::<u64>::bulk("bulk_check")
            .configure(|action| action.label("BulkCheck"))
            .authorize(move |ctx| {
                let allow = allow.clone();
                Box::pin(async move {
                    if !allow.load(SeqCst) {
                        return Ok(false);
                    }
                    match ctx.target() {
                        ActionTarget::Bulk(ids) => Ok(ids.iter().all(|id| *id != 2)),
                        _ => Ok(false),
                    }
                })
            })
            .handler(move |ctx| {
                let handler = handler.clone();
                Box::pin(async move {
                    if let ActionTarget::Bulk(ids) = ctx.target() {
                        handler.fetch_add(ids.len(), SeqCst);
                    }
                    Ok(())
                })
            })
    }

    fn named_page_action(&self, name: &str, label: &str) -> OperationAction {
        let handler = self.handler.clone();
        let allow = self.allow.clone();
        let label = label.to_owned();
        OperationAction::page(name)
            .configure(move |action| action.label(label))
            .authorize(move |_| {
                let allow = allow.clone();
                Box::pin(async move { Ok(allow.load(SeqCst)) })
            })
            .handler(move |_| {
                let handler = handler.clone();
                Box::pin(async move {
                    handler.fetch_add(1, SeqCst);
                    Ok(())
                })
            })
    }

    fn page_slot_action(&self) -> OperationAction {
        self.named_page_action("slot_ping", "SlotPing")
    }
}

#[derive(Clone)]
struct Items {
    counters: Counters,
    embed_slot_action: bool,
}

impl ResourceContract for Items {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Item".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/items")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name"))
    }

    fn form_for(&self, scope: FormScope) -> Schema {
        let mut schema = Self::form();
        if self.embed_slot_action && scope == FormScope::Create {
            schema = schema.component(self.counters.page_slot_action());
        }
        schema
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            self.counters.record_action().into(),
            self.counters.preview_action().into(),
            self.counters.bulk_action().into(),
        ]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(vec![
            Record::new("1", json!({"id": 1, "name": "Alpha"})),
            Record::new("2", json!({"id": 2, "name": "Beta"})),
        ]))
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": *id, "name": "Alpha"}))
    }

    async fn run_action(
        &self,
        _: &Viewer,
        _: &str,
        _: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        self.counters.host_run.fetch_add(1, SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn operation_action_runs_once_in_view_edit_list_and_blocks_revoked_or_missing_record() {
    let counters = Counters::allowing();
    let items = Items {
        counters: counters.clone(),
        embed_slot_action: true,
    };
    let runtime = LivecellRuntime::default();
    let i1 = items.clone();
    runtime
        .page(Items::routes().view_pattern(), move || {
            ViewPage::make(i1.clone())
        })
        .unwrap();
    let i2 = items.clone();
    runtime
        .page(Items::routes().edit_pattern(), move || {
            EditPage::make(i2.clone())
        })
        .unwrap();
    let i3 = items.clone();
    runtime
        .page(Items::routes().create_pattern(), move || {
            CreatePage::make(i3.clone())
        })
        .unwrap();
    let i4 = items.clone();
    runtime
        .page(Items::routes().index_pattern(), move || {
            ListPage::make(i4.clone())
        })
        .unwrap();

    let alice = Viewer::authenticated("alice");
    let method = counters.record_action().method();
    let key = counters.record_action().key(Some("1"));

    // 1. ViewPage：只触发 OperationAction 自己的 handler，不触发 ResourceContract::run_action。
    let mut view = runtime.test("/items/1", alice.clone()).await.unwrap();
    view.assert_see("CheckItemButton");
    view.set(format!("field:{}", modal_field(&key, "note")), "ok")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 1);
    assert_eq!(counters.host_run.load(SeqCst), 0);

    // 2. 失败时保留输入并把字段错误落回 modal_field。
    counters.fail_field.store(true, SeqCst);
    let failed = view
        .set(
            format!("field:{}", crate::sdui::actions::modal_open_field(&key)),
            true,
        )
        .set(format!("field:{}", modal_field(&key, "note")), "keep-me")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 1);
    assert!(failed.effects.iter().any(|effect| matches!(
        effect,
        crate::Effect::Validation { errors }
            if errors.get(modal_field(&key, "note").as_str()).is_some_and(|v| v.to_string().contains("bad note"))
    )));
    view.assert_has_errors().assert_see("keep-me");
    counters.fail_field.store(false, SeqCst);

    // 3. 撤权后再次提交被拒绝，handler 不执行。
    counters.allow.store(false, SeqCst);
    view.set(format!("field:{}", modal_field(&key, "note")), "denied")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 1);
    counters.allow.store(true, SeqCst);

    // 4. EditPage：复用同一份定义，单次提交只执行 1 次。
    let mut edit = runtime.test("/items/1/edit", alice.clone()).await.unwrap();
    edit.set(format!("field:{}", modal_field(&key, "note")), "from-edit")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 2);
    assert_eq!(counters.host_run.load(SeqCst), 0);

    // 5. CreatePage（缺记录）触发 Record 动作被明确拒绝，但嵌入在表单中的 Page 动作自动收集并执行。
    let mut create = runtime.test("/items/create", alice.clone()).await.unwrap();
    create.assert_see("SlotPing");
    create.call(&method, [json!("1")]).await.unwrap();
    assert_eq!(counters.handler.load(SeqCst), 2);
    create
        .call(&counters.page_slot_action().method(), [])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 3);

    // 6. ListPage：批量动作逐条复核（选 1 成功，含无权 2 拒绝）。
    let mut list = runtime.test("/items", alice.clone()).await.unwrap();
    let bulk_method = counters.bulk_action().method();
    list.set("field:$table.items.selected", json!(["1", "2"]))
        .call(&bulk_method, [])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 3);
    list.set("field:$table.items.selected", json!(["1"]))
        .call(&bulk_method, [])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 4);
    assert_eq!(counters.host_run.load(SeqCst), 0);
}

#[tokio::test]
async fn operation_action_two_step_preview_and_custom_page_fly_table_reuse() {
    let counters = Counters::allowing();
    let items = Items {
        counters: counters.clone(),
        embed_slot_action: false,
    };
    let runtime = LivecellRuntime::default();
    let i1 = items.clone();
    runtime
        .page(Items::routes().view_pattern(), move || {
            ViewPage::make(i1.clone())
        })
        .unwrap();

    // 自定义 FlyPage + FlyTable 复用同一个 OperationAction。
    struct CustomBoard {
        counters: Counters,
        table: FlyTable,
    }
    impl PageContract for CustomBoard {
        fn route() -> &'static str {
            "/board"
        }
        fn localized_label(_: &impl PageLanguage) -> String {
            "Board".into()
        }
        fn actions(&self) -> Vec<ResourceAction> {
            vec![self.counters.page_slot_action().into()]
        }
        async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
            self.table.mount(ctx).await
        }
        async fn event(
            &mut self,
            event: ComponentEvent,
            ctx: &mut EventCtx<'_>,
        ) -> Result<(), ResourceError> {
            let _ = self.table.handle_event(&event, ctx).await;
            Ok(())
        }
        fn render(&self, body: &mut PageBody<'_>) {
            body.table(&self.table);
        }
    }
    let c2 = counters.clone();
    runtime
        .page("/board", move || {
            let table = FlyTable::new(
                "board_items",
                MemoryRecords::new(vec![json!({"id": 1, "name": "Alpha"})]),
                |state: &TableState| Table::make(state).column(TextColumn::make("name")),
            )
            .without_url_sync()
            .actions(vec![c2.record_action().into()]);
            FlyPage::new(CustomBoard {
                counters: c2.clone(),
                table,
            })
        })
        .unwrap();

    let alice = Viewer::authenticated("alice");

    // ViewPage 两步预览：跳过第 1 步直接确认被拒 -> 第 1 步只预览不执行 -> 第 2 步确认执行。
    let mut view = runtime.test("/items/1", alice.clone()).await.unwrap();
    let void_method = counters.preview_action().method();
    let void_preview = format!("{void_method}.preview");
    let void_key = counters.preview_action().key(Some("1"));
    view.call(&void_method, [json!("1")]).await.unwrap();
    assert_eq!(counters.handler.load(SeqCst), 0);

    view.set(format!("field:{}", modal_field(&void_key, "reason")), "dup")
        .call(&void_preview, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.preview.load(SeqCst), 1);
    assert_eq!(counters.handler.load(SeqCst), 0);

    view.call(&void_method, [json!("1")]).await.unwrap();
    assert_eq!(counters.handler.load(SeqCst), 1);

    // 自定义 FlyPage 页头 + FlyTable 行动作复用。
    let mut board = runtime.test("/board", alice.clone()).await.unwrap();
    board.assert_see("SlotPing").assert_see("CheckItemButton");
    board
        .call(&counters.page_slot_action().method(), [])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 2);

    let table_method = "fly_action:board_items:check_item";
    let table_key = "fly-action:board_items:check_item:1";
    board
        .set(
            format!("field:{}", modal_field(table_key, "note")),
            "from-table",
        )
        .call(table_method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(counters.handler.load(SeqCst), 3);
}
