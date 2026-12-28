use crate::fly::RefreshPolicy;
use crate::fly::resource::{
    EmbeddedRelation, ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceRoutes, ViewContent, ViewPage, ViewTab,
};
use crate::runtime::TopicMessage;
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::schema::Schema;
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, Table, TableQuery, TableState};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, LiveComponent, MountCtx, MountReason, StreamItem,
    TextColumn, TextInput, Viewer,
};
use crate::store::rendered::RenderedCollections;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

#[derive(Default)]
struct RefreshData {
    rows: Vec<Value>,
    list_policy: Option<RefreshPolicy>,
    view_policy_fn: Option<Arc<dyn Fn(u64) -> Option<RefreshPolicy> + Send + Sync>>,
    relations: Vec<EmbeddedRelation<u64>>,
    use_view_content: bool,
    fail_find_once: bool,
    fail_access_once: bool,
}

#[derive(Clone, Default)]
struct RefreshResource(Arc<Mutex<RefreshData>>);

impl RefreshResource {
    fn with_rows(rows: Vec<Value>) -> Self {
        let res = Self::default();
        res.0.lock().unwrap().rows = rows;
        res
    }
    fn set_rows(&self, rows: Vec<Value>) {
        self.0.lock().unwrap().rows = rows;
    }
    fn set_list_policy(&self, policy: RefreshPolicy) {
        self.0.lock().unwrap().list_policy = Some(policy);
    }
    fn set_view_policy(&self, f: impl Fn(u64) -> Option<RefreshPolicy> + Send + Sync + 'static) {
        self.0.lock().unwrap().view_policy_fn = Some(Arc::new(f));
    }
    fn set_relations(&self, relations: Vec<EmbeddedRelation<u64>>, use_view_content: bool) {
        let mut data = self.0.lock().unwrap();
        data.relations = relations;
        data.use_view_content = use_view_content;
    }
    fn fail_next_find(&self) {
        self.0.lock().unwrap().fail_find_once = true;
    }
    fn fail_next_access(&self) {
        self.0.lock().unwrap().fail_access_once = true;
    }
}

impl ResourceContract for RefreshResource {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/items")
    }
    fn label() -> String {
        "Item".to_string()
    }
    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").label("Title"))
    }
    fn detail_fields() -> &'static [&'static str] {
        &["working"]
    }
    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("title").label("Title"))
    }
    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title"))
            .column(TextColumn::make("working").label("Working"))
    }
    fn list_refresh(&self) -> Option<RefreshPolicy> {
        self.0.lock().unwrap().list_policy.clone()
    }
    fn view_refresh(&self, id: &u64) -> Option<RefreshPolicy> {
        let f = self.0.lock().unwrap().view_policy_fn.clone()?;
        f(*id)
    }
    fn embedded_relations(&self) -> Vec<EmbeddedRelation<u64>> {
        self.0.lock().unwrap().relations.clone()
    }
    fn view_content(&self, _record: &Value) -> Option<ViewContent> {
        let data = self.0.lock().unwrap();
        if !data.use_view_content {
            return None;
        }
        let mut tab = ViewTab::new("main", "Main").detail();
        for rel in &data.relations {
            tab = tab.relation(rel.slug());
        }
        Some(ViewContent::new().tab(tab))
    }
    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        let mut data = self.0.lock().unwrap();
        if data.fail_access_once {
            data.fail_access_once = false;
            return Err(ResourceError::new(
                ResourceErrorKind::Failed,
                "transient auth outage",
            ));
        }
        Ok(ResourceAccess::all())
    }
    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.0.lock().unwrap().rows.clone();
        MemoryRecords::new(rows)
            .load(query)
            .await
            .map_err(ResourceError::from)
    }
    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        let mut data = self.0.lock().unwrap();
        if data.fail_find_once {
            data.fail_find_once = false;
            return Err(ResourceError::new(
                ResourceErrorKind::Failed,
                "transient db timeout",
            ));
        }
        data.rows
            .iter()
            .find(|r| r["id"].as_u64() == Some(*id))
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing"))
    }
    async fn delete(&self, _: &Viewer, id: &u64) -> Result<(), ResourceError> {
        self.0
            .lock()
            .unwrap()
            .rows
            .retain(|r| r["id"].as_u64() != Some(*id));
        Ok(())
    }
}

fn mount_ctx<'a>(path: &str, params: BTreeMap<String, String>, viewer: &'a Viewer) -> MountCtx<'a> {
    MountCtx::new(
        path,
        Arc::from(path),
        params,
        None,
        viewer,
        MountReason::Initial,
    )
}

fn event_ctx_with_store(viewer: &Viewer, store: Value) -> EventCtx<'_> {
    let mut ctx = EventCtx::new(viewer);
    ctx.set_fields(Some((
        Arc::new(store),
        Arc::new(RenderedCollections::default()),
    )));
    ctx
}

#[tokio::test]
async fn list_page_conditional_poll_stops_on_terminal_and_resets_after_mutation() {
    let res = RefreshResource::with_rows(vec![
        json!({"id": 1, "title": "Job A", "working": true}),
        json!({"id": 2, "title": "Job B", "working": false}),
    ]);
    res.set_list_policy(
        RefreshPolicy::new()
            .refresh_every_unchecked(Duration::from_millis(50))
            .while_any_row(|row| row["working"] == true)
            .max_polls(1),
    );
    let viewer = Viewer::authenticated("u-1");
    let mut page = ListPage::make(res.clone());
    let mut mctx = mount_ctx("/items", BTreeMap::new(), &viewer);
    page.mount(&mut mctx).await.unwrap();
    assert_eq!(
        page.streams().iter().map(|s| s.key()).collect::<Vec<_>>(),
        vec!["$list-refresh.poll"]
    );

    // 瞬态鉴权失败：静默跳过、不弹 Toast、不清空页面。
    res.fail_next_access();
    let mut err_ctx = event_ctx_with_store(&viewer, json!({}));
    page.silent_reload(&mut err_ctx).await.unwrap();
    let err_out = err_ctx.into_output();
    assert!(!err_out.render_page && err_out.notifications.is_empty());

    // 首次 poll 命中 max_polls(1) 后停流。
    let mut poll_ctx = event_ctx_with_store(&viewer, json!({}));
    page.on_stream(
        StreamItem::new("$list-refresh.poll".into(), Value::Null),
        &mut poll_ctx,
    )
    .await
    .unwrap();
    assert!(poll_ctx.will_render_page() && page.streams().is_empty());

    // 删除成功后 reset_polls() 恢复轮询预算。
    let mut del_ctx = event_ctx_with_store(&viewer, json!({}));
    page.event(
        ComponentEvent {
            target: crate::fly::resource::ACTION_DELETE.into(),
            payload: Value::Null,
            operation: ComponentOperation::Call {
                params: vec![json!(2)],
                metadata: Value::Null,
            },
        },
        &mut del_ctx,
    )
    .await
    .unwrap();
    assert_eq!(page.streams().len(), 1);

    // 全部行退出 working 态后，poll 重载并自动停流。
    res.set_rows(vec![json!({"id": 1, "title": "Job A", "working": false})]);
    let mut done_ctx = event_ctx_with_store(&viewer, json!({}));
    page.on_stream(
        StreamItem::new("$list-refresh.poll".into(), Value::Null),
        &mut done_ctx,
    )
    .await
    .unwrap();
    assert!(page.streams().is_empty());
}

#[tokio::test]
async fn list_page_topic_coalescing_defers_while_modal_open_and_flushes_on_close() {
    let res = RefreshResource::with_rows(vec![json!({"id": 1, "title": "Initial"})]);
    let viewer = Viewer::authenticated("u-1");
    let mut page = ListPage::make(res.clone()).refresh_policy(
        RefreshPolicy::on_topic("items:changed")
            .coalesce_within_unchecked(Duration::from_millis(20)),
    );
    let mut mctx = mount_ctx("/items", BTreeMap::new(), &viewer);
    page.mount(&mut mctx).await.unwrap();
    assert_eq!(mctx.subscribed_topics(), vec!["items:changed"]);

    let msg = TopicMessage::new("items:changed", "changed", Value::Null);
    let mut info_ctx = event_ctx_with_store(&viewer, json!({}));
    page.info(&msg, &mut info_ctx).await.unwrap();
    page.info(&msg, &mut info_ctx).await.unwrap();
    let info_out = info_ctx.into_output();
    assert!(!info_out.render_page && info_out.streams.len() == 1);
    assert_eq!(info_out.streams[0].key(), "$list-refresh.flush");

    res.set_rows(vec![json!({"id": 1, "title": "Updated"})]);
    let mut busy_ctx = event_ctx_with_store(&viewer, json!({"$ui:modal:edit": true}));
    page.on_stream(
        StreamItem::new("$list-refresh.flush".into(), Value::Null),
        &mut busy_ctx,
    )
    .await
    .unwrap();
    assert!(!busy_ctx.will_render_page());
    assert_eq!(
        page.table_state().loaded_records()[0].value()["title"],
        "Initial"
    );

    let mut close_ctx = event_ctx_with_store(&viewer, json!({"$ui:modal:edit": false}));
    page.event(
        ComponentEvent {
            target: "$ui:modal:edit".into(),
            payload: json!(false),
            operation: ComponentOperation::Update {
                value: json!(false),
            },
        },
        &mut close_ctx,
    )
    .await
    .unwrap();
    assert_eq!(
        page.table_state().loaded_records()[0].value()["title"],
        "Updated"
    );
}

#[tokio::test]
async fn view_page_dynamic_topic_transient_failure_and_embedded_forwarding() {
    let parent = RefreshResource::with_rows(vec![
        json!({"id": 1, "title": "Channel 1", "working": true}),
    ]);
    parent.set_view_policy(|id| {
        Some(
            RefreshPolicy::on_topic(format!("channel:{id}"))
                .refresh_every_unchecked(Duration::from_millis(50))
                .while_record(|rec| rec["working"] == true),
        )
    });
    let child_acc =
        RefreshResource::with_rows(vec![json!({"id": 10, "title": "Acc 1", "working": true})]);
    let child_acc_factory = child_acc.clone();
    let (acc_badges, log_badges) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (acc_c, log_c) = (acc_badges.clone(), log_badges.clone());

    let viewer = Viewer::authenticated("u-1");
    let mut view = ViewPage::make(parent.clone())
        .schema_state_with(|rec| json!({"$available_site_options": [rec["title"]]}))
        .relation(
            EmbeddedRelation::configured("accounts", "Accounts", move |_| {
                ListPage::make(child_acc_factory.clone()).refresh_policy(
                    RefreshPolicy::on_topic("accounts:changed")
                        .refresh_every_unchecked(Duration::from_millis(50))
                        .while_any_row(|r| r["working"] == true),
                )
            })
            .badge_count(move |_, _| {
                let c = acc_c.clone();
                async move { Some(c.fetch_add(1, Ordering::SeqCst) + 1) }
            }),
        )
        .relation(
            EmbeddedRelation::new("logs", "Logs", |_| RefreshResource::with_rows(vec![]))
                .badge_count(move |_, _| {
                    let c = log_c.clone();
                    async move { Some(c.fetch_add(1, Ordering::SeqCst) + 1) }
                }),
        );

    let mut mctx = mount_ctx(
        "/items/1",
        BTreeMap::from([("id".into(), "1".into())]),
        &viewer,
    );
    view.mount(&mut mctx).await.unwrap();
    assert_eq!(
        mctx.subscribed_topics(),
        vec!["channel:1", "accounts:changed"]
    );
    let keys: Vec<String> = view
        .streams()
        .into_iter()
        .map(|s| s.key().to_owned())
        .collect();
    assert_eq!(
        keys,
        vec!["$view-refresh.poll", "rel:accounts:$list-refresh.poll"]
    );
    assert_eq!(
        view.schema_state(),
        json!({"$available_site_options": ["Channel 1"]})
    );

    // 父页瞬态 find 失败保留旧记录不白屏。
    parent.fail_next_find();
    let mut transient_ctx = event_ctx_with_store(&viewer, json!({}));
    view.on_stream(
        StreamItem::new("$view-refresh.poll".into(), Value::Null),
        &mut transient_ctx,
    )
    .await
    .unwrap();
    assert!(!transient_ctx.will_render_page() && view.record()["title"] == "Channel 1");

    // 子表 topic 广播并启动带 rel:accounts: 前缀的 flush 流，随后剥离前缀路由子表重载停流。
    let mut info_ctx = event_ctx_with_store(&viewer, json!({}));
    view.info(
        &TopicMessage::new("accounts:changed", "changed", Value::Null),
        &mut info_ctx,
    )
    .await
    .unwrap();
    let info_out = info_ctx.into_output();
    assert!(!info_out.render_page && info_out.streams.len() == 1);
    assert_eq!(
        info_out.streams[0].key(),
        "rel:accounts:$list-refresh.flush"
    );

    child_acc.set_rows(vec![
        json!({"id": 10, "title": "Acc Done", "working": false}),
    ]);
    let mut flush_ctx = event_ctx_with_store(&viewer, json!({}));
    view.on_stream(
        StreamItem::new("rel:accounts:$list-refresh.flush".into(), Value::Null),
        &mut flush_ctx,
    )
    .await
    .unwrap();
    assert!(flush_ctx.will_render_page());
    let keys_after: Vec<String> = view
        .streams()
        .into_iter()
        .map(|s| s.key().to_owned())
        .collect();
    assert_eq!(keys_after, vec!["$view-refresh.poll"]);

    // 子表 mutating call 刷新全部 Tab 角标（含非激活 logs）。
    let (acc_before, log_before) = (
        acc_badges.load(Ordering::SeqCst),
        log_badges.load(Ordering::SeqCst),
    );
    let mut del_ctx = event_ctx_with_store(&viewer, json!({}));
    view.event(
        ComponentEvent {
            target: "fly_delete:accounts".into(),
            payload: Value::Null,
            operation: ComponentOperation::Call {
                params: vec![json!(10)],
                metadata: Value::Null,
            },
        },
        &mut del_ctx,
    )
    .await
    .unwrap();
    assert!(acc_badges.load(Ordering::SeqCst) > acc_before);
    assert!(log_badges.load(Ordering::SeqCst) > log_before);

    // view_content 同主题多子表流 key 互不碰撞。
    let vc_parent =
        RefreshResource::with_rows(vec![json!({"id": 1, "title": "VC", "working": false})]);
    let r1 = RefreshResource::with_rows(vec![json!({"id": 1, "title": "A", "working": true})]);
    let r2 = RefreshResource::with_rows(vec![json!({"id": 2, "title": "B", "working": true})]);
    vc_parent.set_relations(
        vec![
            EmbeddedRelation::configured("alpha", "Alpha", move |_| {
                ListPage::make(r1.clone()).refresh_policy(
                    RefreshPolicy::new().refresh_every_unchecked(Duration::from_millis(50)),
                )
            }),
            EmbeddedRelation::configured("beta", "Beta", move |_| {
                ListPage::make(r2.clone()).refresh_policy(
                    RefreshPolicy::new().refresh_every_unchecked(Duration::from_millis(50)),
                )
            }),
        ],
        true,
    );
    let mut vc_view = ViewPage::make(vc_parent);
    let mut vc_mctx = mount_ctx(
        "/items/1",
        BTreeMap::from([("id".into(), "1".into())]),
        &viewer,
    );
    vc_view.mount(&mut vc_mctx).await.unwrap();
    let vc_keys: Vec<String> = vc_view
        .streams()
        .into_iter()
        .map(|s| s.key().to_owned())
        .collect();
    assert_eq!(
        vc_keys,
        vec![
            "rel:alpha:$list-refresh.poll",
            "rel:beta:$list-refresh.poll"
        ]
    );
}
