//! `FlyPage<P>` 自动刷新与 `PageContract` 扩展能力测试：
//! 验证 topic 合并窗口刷新只读目标（`State`/`Table`）且绝不覆盖用户正在编辑的脏 `FlyForm`、
//! 定时流刷新、自定义 `head`/`info`/`streams`/`on_stream` 透传、交互忙态跳过与撤权停刷。

use super::admin_panel;
use crate::fly::pages::{FlyPage, PageBody, PageContract, PageScope, PageWorkbench};
use crate::fly::parts::{FlyForm, FlyFormRender, FlyTable};
use crate::fly::{RefreshPolicy, ResourceError};
use crate::sdui::table::{MemoryRecords, Table, TextColumn};
use crate::sdui::{
    ComponentEvent, ComponentOperation, ConnectOutcome, ConnectedPage, Effect, EventCtx, HeadTag,
    Infolist, LiveComponent, LiveTest, LivecellRuntime, MountCtx, MountReason, PageLanguage,
    Schema, StreamItem, StreamSpec, TextEntry, TextInput, TopicMessage, Viewer,
};
use crate::store::rendered::RenderedCollections;
use futures_util::stream;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
struct LiveMarketStore {
    batch: Arc<AtomicUsize>,
    rate: Arc<Mutex<String>>,
    syncs: Arc<AtomicUsize>,
    allowed: Arc<AtomicBool>,
    custom_info: Arc<AtomicUsize>,
    custom_stream: Arc<AtomicUsize>,
}

impl LiveMarketStore {
    fn new() -> Self {
        Self {
            batch: Arc::new(AtomicUsize::new(1)),
            rate: Arc::new(Mutex::new("INIT-10".to_owned())),
            syncs: Arc::new(AtomicUsize::new(0)),
            allowed: Arc::new(AtomicBool::new(true)),
            custom_info: Arc::new(AtomicUsize::new(0)),
            custom_stream: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct RefreshWorkbenchPage {
    store: LiveMarketStore,
    policy: RefreshPolicy,
    batch: usize,
    rate: String,
    custom_stream_enabled: bool,
}

impl RefreshWorkbenchPage {
    fn new(store: LiveMarketStore, policy: RefreshPolicy, custom_stream_enabled: bool) -> Self {
        let batch = store.batch.load(Ordering::SeqCst);
        let rate = store.rate.lock().unwrap().clone();
        Self {
            batch,
            rate,
            store,
            policy,
            custom_stream_enabled,
        }
    }

    fn schema() -> Schema {
        Schema::new().component(TextInput::make("rate").label("税率标签").required())
    }
}

impl PageContract for RefreshWorkbenchPage {
    fn route() -> &'static str {
        "refresh-workbench"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "自动刷新工作台".to_owned()
    }

    fn refresh_policy(&self) -> Option<RefreshPolicy> {
        Some(self.policy.clone())
    }

    fn head(&self) -> Vec<HeadTag> {
        vec![HeadTag::meta_name("description", "market-live")]
    }

    async fn allows(&self, _viewer: &Viewer) -> Result<bool, ResourceError> {
        Ok(self.store.allowed.load(Ordering::SeqCst))
    }

    fn configure(&self, wb: &mut PageWorkbench<Self>) {
        let form = FlyForm::new().without_confirm_leave();
        let table = FlyTable::new("preview", MemoryRecords::new([]), |state| {
            Table::make(state).column(TextColumn::make("quote").label("报价"))
        });
        wb.form(
            "rule",
            form,
            |_, _| Self::schema(),
            |page, _| json!({ "rate": page.rate }),
            |page, _, data| {
                let store = page.store.clone();
                async move {
                    let rate = data
                        .get("rate")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    *store.rate.lock().unwrap() = rate.clone();
                    Ok(json!({ "rate": rate }))
                }
            },
        )
        .table("preview", table, |page, _| {
            let batch = page.batch;
            MemoryRecords::new([json!({
                "id": "r-1",
                "quote": format!("quote#b{batch}"),
            })])
        });
    }

    async fn sync_state(
        &mut self,
        _scope: &PageScope,
        _viewer: &Viewer,
    ) -> Result<(), ResourceError> {
        self.store.syncs.fetch_add(1, Ordering::SeqCst);
        self.batch = self.store.batch.load(Ordering::SeqCst);
        self.rate = self.store.rate.lock().unwrap().clone();
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        if !self.custom_stream_enabled {
            return Vec::new();
        }
        vec![StreamSpec::new(
            "custom.ping",
            stream::once(async { Ok(json!({ "ok": true })) }),
        )]
    }

    async fn on_stream(
        &mut self,
        item: StreamItem,
        _ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if item.key() == "custom.ping" {
            self.store.custom_stream.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn info(
        &mut self,
        message: &TopicMessage,
        _ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if message.topic == "custom.notice" {
            self.store.custom_info.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.infolist(
            Infolist::make(json!({ "batch": format!("batch#{}", self.batch) }))
                .entry(TextEntry::make("batch").label("批次")),
        )
        .form_part("rule", FlyFormRender::new().submit_label("保存"))
        .table_part("preview");
    }
}

async fn connect_page(page: &mut LiveTest<'_>) -> ConnectedPage {
    let ConnectOutcome::Attached(attached) = page.connect().await.unwrap() else {
        panic!("expected attached page");
    };
    attached
}

async fn next_morph(connected: &mut ConnectedPage) -> String {
    let wait = async {
        loop {
            let push = connected.receiver.recv().await.unwrap();
            if let (true, Some(Effect::Morph { html, .. })) =
                (push.applies_to(&connected.page), push.effect())
            {
                return html;
            }
        }
    };
    tokio::time::timeout(EVENT_LIMIT, wait)
        .await
        .unwrap_or_else(|_| panic!("no morph pushed within {EVENT_LIMIT:?}"))
}

#[tokio::test]
async fn fly_page_topic_coalesce_refreshes_readonly_without_overwriting_dirty_form() {
    let store = LiveMarketStore::new();
    let policy = RefreshPolicy::on_topic("market.updated")
        .coalesce_within_unchecked(Duration::from_millis(20));
    let runtime = LivecellRuntime::default();
    let store_factory = store.clone();
    admin_panel()
        .fly_page(move || RefreshWorkbenchPage::new(store_factory.clone(), policy.clone(), false))
        .register(&runtime)
        .unwrap();

    let mut page = runtime
        .test("/admin/refresh-workbench", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let mut conn = connect_page(&mut page).await;
    page.assert_see("batch#1");
    page.assert_see("quote#b1");
    page.assert_see("INIT-10");
    assert_eq!(store.syncs.load(Ordering::SeqCst), 1);

    // 用户编辑表单但不提交，表单进入脏态。
    page.set("field:rate", "USER-DRAFT-99")
        .sync()
        .await
        .unwrap();
    page.assert_see("USER-DRAFT-99");

    // 后端批次与服务端默认税率均发生变化，连续发出 3 条 topic 信号。
    store.batch.store(2, Ordering::SeqCst);
    *store.rate.lock().unwrap() = "SERVER-NEW-55".to_owned();
    for _ in 0..3 {
        runtime
            .publish("market.updated", "changed", json!({}))
            .await
            .unwrap();
    }

    let html = next_morph(&mut conn).await;
    assert_eq!(
        store.syncs.load(Ordering::SeqCst),
        2,
        "three topic signals must coalesce into a single sync_state"
    );
    assert!(html.contains("batch#2"), "readonly state updated: {html}");
    assert!(html.contains("quote#b2"), "readonly table updated: {html}");
    assert!(
        html.contains("USER-DRAFT-99"),
        "dirty FlyForm input must not be overwritten: {html}"
    );
    assert!(
        !html.contains("SERVER-NEW-55"),
        "server form value must not clobber dirty FlyForm: {html}"
    );
}

#[tokio::test]
async fn fly_page_topic_deferred_while_modal_open_refreshes_on_close() {
    let store = LiveMarketStore::new();
    let mut page = FlyPage::new(RefreshWorkbenchPage::new(
        store.clone(),
        RefreshPolicy::on_topic("market.updated"),
        false,
    ));
    let viewer = Viewer::authenticated("alice");
    let mut mount = MountCtx::new(
        "/admin/refresh-workbench",
        Arc::from("/admin/refresh-workbench"),
        BTreeMap::new(),
        None,
        &viewer,
        MountReason::Initial,
    );
    page.mount(&mut mount).await.unwrap();
    let mounted = store.syncs.load(Ordering::SeqCst);

    let ctx_with = |fields| {
        let mut ctx = EventCtx::new(&viewer);
        ctx.set_fields(Some((
            Arc::new(fields),
            Arc::new(RenderedCollections::default()),
        )));
        ctx
    };
    let mut busy = ctx_with(json!({ "$ui:modal:confirm": true }));
    page.info(
        &TopicMessage {
            topic: "market.updated".to_owned(),
            name: "changed".to_owned(),
            payload: Value::Null,
        },
        &mut busy,
    )
    .await
    .unwrap();
    page.on_stream(
        StreamItem::new("$fly-page-refresh.flush".to_owned(), Value::Null),
        &mut busy,
    )
    .await
    .unwrap();
    assert_eq!(store.syncs.load(Ordering::SeqCst), mounted);

    let mut closed = ctx_with(json!({ "$ui:modal:confirm": false }));
    page.event(
        ComponentEvent {
            target: "field:$ui:modal:confirm".to_owned(),
            payload: json!({ "value": false }),
            operation: ComponentOperation::Update {
                value: json!(false),
            },
        },
        &mut closed,
    )
    .await
    .unwrap();
    assert_eq!(store.syncs.load(Ordering::SeqCst), mounted + 1);
}

#[tokio::test]
async fn fly_page_poll_stream_passthrough_interaction_and_access_revocation() {
    let store = LiveMarketStore::new();
    let policy = RefreshPolicy::new()
        .refresh_every_unchecked(Duration::from_millis(20))
        .max_polls(1);
    let runtime = LivecellRuntime::default();
    let store_factory = store.clone();
    admin_panel()
        .fly_page(move || RefreshWorkbenchPage::new(store_factory.clone(), policy.clone(), true))
        .register(&runtime)
        .unwrap();

    let mut page = runtime
        .test("/admin/refresh-workbench", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let mut conn = connect_page(&mut page).await;
    store.batch.store(5, Ordering::SeqCst);

    let mut html = String::new();
    for _ in 0..3 {
        html = next_morph(&mut conn).await;
        if html.contains("batch#5") {
            break;
        }
    }
    assert!(
        html.contains("batch#5"),
        "poll stream refreshed state: {html}"
    );
    assert!(
        html.contains("quote#b5"),
        "poll stream refreshed table: {html}"
    );
    assert_eq!(store.custom_stream.load(Ordering::SeqCst), 1);

    // 验证 head / info 透传、交互忙态跳过刷新与权限撤销拒绝。
    let direct_store = LiveMarketStore::new();
    let mut direct = FlyPage::new(RefreshWorkbenchPage::new(
        direct_store.clone(),
        RefreshPolicy::new().refresh_every_unchecked(Duration::from_millis(20)),
        false,
    ));
    assert_eq!(direct.head().len(), 1);

    let viewer = Viewer::authenticated("alice");
    let mut busy_ctx = EventCtx::new(&viewer);
    busy_ctx.set_fields(Some((
        Arc::new(json!({ "$ui:modal:confirm": true })),
        Arc::new(RenderedCollections::default()),
    )));
    direct
        .on_stream(
            StreamItem::new("$fly-page-refresh.poll".to_owned(), Value::Null),
            &mut busy_ctx,
        )
        .await
        .unwrap();
    assert!(!busy_ctx.will_render_page());
    assert_eq!(direct_store.syncs.load(Ordering::SeqCst), 0);

    let mut info_ctx = EventCtx::new(&viewer);
    direct
        .info(
            &TopicMessage {
                topic: "custom.notice".to_owned(),
                name: "ping".to_owned(),
                payload: Value::Null,
            },
            &mut info_ctx,
        )
        .await
        .unwrap();
    assert_eq!(direct_store.custom_info.load(Ordering::SeqCst), 1);

    direct_store.allowed.store(false, Ordering::SeqCst);
    let mut denied_ctx = EventCtx::new(&viewer);
    let err = direct
        .on_stream(
            StreamItem::new("$fly-page-refresh.poll".to_owned(), Value::Null),
            &mut denied_ctx,
        )
        .await
        .unwrap_err();
    assert_eq!(err.kind(), crate::LiveErrorKind::Forbidden);
    assert!(direct.head().is_empty());
    assert!(direct.streams().is_empty());
}
