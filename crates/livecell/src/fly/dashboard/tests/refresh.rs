use super::*;
use crate::fly::RefreshPolicy;
use crate::fly::dashboard::{ACTION_RETRY, DashboardFilters, DashboardLoadCtx, DashboardPage};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, LiveComponent, MountCtx, MountReason, StreamItem,
    TopicMessage,
};
use crate::store::rendered::RenderedCollections;
use serde_json::json;
use std::collections::BTreeMap;

#[tokio::test]
async fn dashboard_topic_deferred_while_modal_open_reloads_on_close() {
    let card = reading("Direct", Ok(WidgetData::new(7.0)));
    let mut page = DashboardPage::make(Board(vec![card.clone()]))
        .refresh_policy(RefreshPolicy::on_topic("metrics.updated"));
    let viewer = Viewer::authenticated("alice");
    let mut mount = MountCtx::new(
        "/admin",
        Arc::from("/admin"),
        BTreeMap::new(),
        None,
        &viewer,
        MountReason::Remount,
    );
    page.mount(&mut mount).await.unwrap();
    assert_eq!(card.loads(), 1);

    let ctx_with = |store| {
        let mut ctx = EventCtx::new(&viewer);
        ctx.set_fields(Some((
            Arc::new(store),
            Arc::new(RenderedCollections::default()),
        )));
        ctx
    };
    let mut busy = ctx_with(json!({ "$ui:modal:help": true }));
    page.info(
        &TopicMessage::new("metrics.updated", "tick", json!({})),
        &mut busy,
    )
    .await
    .unwrap();
    page.on_stream(
        StreamItem::new("$dashboard-refresh.flush".to_owned(), json!(null)),
        &mut busy,
    )
    .await
    .unwrap();
    assert_eq!(card.loads(), 1);

    let mut closed = ctx_with(json!({ "$ui:modal:help": false }));
    page.event(
        ComponentEvent {
            target: "field:$ui:modal:help".to_owned(),
            payload: json!({ "value": false }),
            operation: ComponentOperation::Update {
                value: json!(false),
            },
        },
        &mut closed,
    )
    .await
    .unwrap();
    assert_eq!(card.loads(), 2);
}

#[derive(Clone)]
struct RefreshBoard {
    cards: Vec<Reading>,
    policy: RefreshPolicy,
}

impl DashboardContract for RefreshBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Live Overview".to_owned()
    }

    fn refresh_policy(&self) -> Option<RefreshPolicy> {
        Some(self.policy.clone())
    }

    fn widgets(&self) -> DashboardWidgets {
        self.cards
            .iter()
            .cloned()
            .fold(DashboardWidgets::new(), DashboardWidgets::widget)
    }
}

#[tokio::test]
async fn dashboard_topic_coalescing_reloads_cards_and_keeps_stale_on_transient_failure() {
    let rev = reading("Revenue", Ok(WidgetData::new(100.0)));
    let policy = RefreshPolicy::on_topic("metrics.updated")
        .coalesce_within_unchecked(Duration::from_millis(20));
    let board = RefreshBoard {
        cards: vec![rev.clone()],
        policy,
    };
    let runtime = runtime_with(move || board.clone(), open());
    let mut page = runtime
        .test("/admin", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let (mut html, mut conn) = connected(&mut page).await;
    while html.contains("data-state=\"loading\"") {
        html = pushed(&mut conn).await;
    }
    assert!(html.contains("100"), "{html}");
    assert_eq!(rev.loads(), 1);

    rev.answer(Ok(WidgetData::new(250.0)));
    for _ in 0..3 {
        runtime
            .publish("metrics.updated", "tick", json!({}))
            .await
            .unwrap();
    }
    let updated = pushed(&mut conn).await;
    assert!(updated.contains("250"), "{updated}");
    assert_eq!(
        rev.loads(),
        2,
        "three topic signals must coalesce into one reload"
    );

    rev.answer(Err(ResourceError::failed("temporary outage")));
    runtime
        .publish("metrics.updated", "tick", json!({}))
        .await
        .unwrap();
    let stale = pushed(&mut conn).await;
    assert!(stale.contains("250"), "must keep previous reading: {stale}");
    assert!(
        stale.contains("data-kxed-stale=\"true\""),
        "must mark stale on transient failure: {stale}"
    );
    assert_eq!(rev.loads(), 3);
}

#[tokio::test]
async fn dashboard_poll_stream_reloads_and_skips_while_user_interacting() {
    let rev = reading("Revenue", Ok(WidgetData::new(10.0)));
    let policy = RefreshPolicy::new()
        .refresh_every_unchecked(Duration::from_millis(20))
        .max_polls(1);
    let board = RefreshBoard {
        cards: vec![rev.clone()],
        policy,
    };
    let runtime = runtime_with(move || board.clone(), open());
    let mut page = runtime
        .test("/admin", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let (mut html, mut conn) = connected(&mut page).await;
    while html.contains("data-state=\"loading\"") {
        html = pushed(&mut conn).await;
    }
    assert!(html.contains("10"), "{html}");
    assert_eq!(rev.loads(), 1);

    rev.answer(Ok(WidgetData::new(42.0)));
    let polled = pushed(&mut conn).await;
    assert!(polled.contains("42"), "{polled}");
    assert_eq!(rev.loads(), 2);

    // 验证 DashboardPage::refresh_policy 构造器与交互忙态拦截。
    let direct_card = reading("Direct", Ok(WidgetData::new(7.0)));
    let mut direct = DashboardPage::make(Board(vec![direct_card.clone()]))
        .refresh_policy(RefreshPolicy::new().refresh_every_unchecked(Duration::from_millis(20)));
    let viewer = Viewer::authenticated("alice");
    let mut ctx = EventCtx::new(&viewer);
    ctx.set_fields(Some((
        Arc::new(json!({ "$ui:modal:help": true })),
        Arc::new(RenderedCollections::default()),
    )));
    direct
        .on_stream(
            StreamItem::new(
                "$dashboard-refresh.poll".to_owned(),
                serde_json::Value::Null,
            ),
            &mut ctx,
        )
        .await
        .unwrap();
    assert!(!ctx.will_render_page());
    assert_eq!(direct_card.loads(), 0);
}

#[derive(Clone)]
struct FlakyContextWidget {
    heading: &'static str,
    should_fail: Arc<AtomicBool>,
}

impl DashboardWidget for FlakyContextWidget {
    type Data = u64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<u64>, ResourceError> {
        Ok(WidgetData::new(0))
    }

    async fn load_with_context(
        &self,
        _viewer: &Viewer,
        _filters: &DashboardFilters,
        context: &DashboardLoadCtx,
    ) -> Result<WidgetData<u64>, ResourceError> {
        let base = context
            .get::<u64>()
            .copied()
            .ok_or_else(|| ResourceError::failed("missing context"))?;
        if self.should_fail.load(Ordering::SeqCst) {
            return Err(ResourceError::failed("widget transient failure"));
        }
        Ok(WidgetData::new(base + 1))
    }

    fn build(&self, total: Option<&u64>) -> StatWidget {
        let card = StatWidget::make().heading(self.heading);
        match total {
            Some(total) => card.stat(Stat::number("Count", *total as f64)),
            None => card,
        }
    }
}

#[derive(Clone)]
struct RetryContextBoard {
    context_loads: Arc<AtomicUsize>,
    fail_second: Arc<AtomicBool>,
}

impl DashboardContract for RetryContextBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Retry Context".to_owned()
    }

    async fn load_context(
        &self,
        _viewer: &Viewer,
        _filters: &DashboardFilters,
    ) -> Result<DashboardLoadCtx, ResourceError> {
        self.context_loads.fetch_add(1, Ordering::SeqCst);
        Ok(DashboardLoadCtx::new(99u64))
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
            .widget(FlakyContextWidget {
                heading: "Healthy",
                should_fail: Arc::new(AtomicBool::new(false)),
            })
            .widget(FlakyContextWidget {
                heading: "Flaky",
                should_fail: Arc::clone(&self.fail_second),
            })
    }
}

#[tokio::test]
async fn dashboard_first_screen_single_card_retry_reuses_first_context() {
    let context_loads = Arc::new(AtomicUsize::new(0));
    let fail_second = Arc::new(AtomicBool::new(true));
    let board = RetryContextBoard {
        context_loads: Arc::clone(&context_loads),
        fail_second: Arc::clone(&fail_second),
    };
    let runtime = runtime_with(move || board.clone(), open());
    let mut page = runtime
        .test("/admin", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = settled(&mut page).await;
    assert_eq!(context_loads.load(Ordering::SeqCst), 1);
    assert!(card(&html, "Flaky").contains(ACTION_RETRY), "{html}");

    fail_second.store(false, Ordering::SeqCst);
    page.call(ACTION_RETRY, [json!(1)]).await.unwrap();
    assert!(
        card(page.html(), "Flaky").contains("100"),
        "{}",
        page.html()
    );
    assert_eq!(
        context_loads.load(Ordering::SeqCst),
        1,
        "single-card retry right after first screen must reuse first_context"
    );
}
