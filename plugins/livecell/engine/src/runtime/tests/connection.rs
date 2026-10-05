use super::*;
use crate::{ComponentFuture, Html, QueryContext};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Page;

impl LiveComponent for Page {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("private:page");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        context.return_value(json!("ok"));
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<div></div>")
    }
}

struct DroppedPage(Arc<std::sync::atomic::AtomicUsize>);

impl LiveComponent for DroppedPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:lease");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<div></div>")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }
}

pub(super) async fn connect_attached(
    runtime: &LivecellRuntime,
    message: ClientMessage,
    viewer: &Viewer,
) -> ConnectedPage {
    match runtime.connect(message, viewer).await.unwrap() {
        ConnectOutcome::Attached(page) => page,
        ConnectOutcome::Remount(_) => panic!("expected attached page"),
    }
}

fn connect_message(mounted: &MountedPage) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "connect-1".to_string(),
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    }
}

#[tokio::test]
async fn active_connection_prevents_expiry_until_disconnect() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_millis(5),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/page", || Page).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/page", None, viewer.clone()).await.unwrap();
    let connected = connect_attached(&runtime, connect_message(&mounted), &viewer).await;
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&connected.session)
        .unwrap()
        .pages
        .get_mut(&mounted.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_millis(10);
    runtime.sweep_expired().await;
    assert!(runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&mounted.page));

    runtime.disconnect(&connected.session, &connected.page);
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&connected.session)
        .unwrap()
        .pages
        .get_mut(&mounted.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_millis(10);
    runtime.sweep_expired().await;
    assert!(!runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&mounted.page));
}

#[tokio::test]
async fn reconnect_reauthorizes_saved_topics() {
    let runtime = LivecellRuntime::default();
    let allowed = Arc::new(AtomicBool::new(true));
    let policy = allowed.clone();
    runtime.topic_authorizer(crate::TopicAuthorizer::new(move |_, _| {
        policy.load(Ordering::Acquire)
    }));
    runtime.page("/page", || Page).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/page", None, viewer.clone()).await.unwrap();

    allowed.store(false, Ordering::Release);
    assert!(matches!(
        runtime.connect(connect_message(&mounted), &viewer).await,
        Err(RuntimeError::Unauthorized)
    ));
    assert_eq!(
        runtime
            .inner
            .sessions
            .lock()
            .unwrap()
            .get(&mounted.session)
            .unwrap()
            .pages
            .get(&mounted.page)
            .unwrap()
            .active_connections,
        0
    );
}

#[tokio::test]
async fn a_connect_with_a_diverged_revision_is_a_revision_conflict() {
    let runtime = LivecellRuntime::default();
    runtime.page("/page", || Page).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/page", None, viewer.clone()).await.unwrap();
    let mut message = connect_message(&mounted);
    message.revision += 1;
    assert!(matches!(
        runtime.connect(message, &viewer).await,
        Err(RuntimeError::Revision {
            expected: 0,
            actual: 1
        })
    ));
}

#[tokio::test]
async fn pushed_effect_uses_the_current_page_revision() {
    let runtime = LivecellRuntime::default();
    runtime.page("/page", || Page).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/page", None, viewer.clone()).await.unwrap();
    let mut connected = connect_attached(&runtime, connect_message(&mounted), &viewer).await;
    let mut mutation = connect_message(&mounted);
    mutation.kind = ClientKind::Event;
    mutation.event_id = "post-1".to_string();
    mutation.target = "update".to_string();
    mutation.calls.push(crate::ComponentCall {
        method: "update".to_string(),
        params: Vec::new(),
        metadata: json!({}),
    });
    assert_eq!(runtime.handle(mutation, &viewer).await.unwrap().revision, 1);

    assert_eq!(
        runtime
            .broadcast(Effect::Event {
                name: "server:push".to_string(),
                payload: json!({}),
            })
            .unwrap(),
        1
    );
    let effect = connected.receiver.recv().await.unwrap().effect().unwrap();
    let response = runtime
        .effect_response(&connected.session, &connected.page, &viewer, effect)
        .await
        .unwrap();
    assert_eq!(response.revision, 1);
    assert_eq!(response.event_id, None);
}

#[tokio::test]
async fn one_connected_page_does_not_keep_a_disconnected_sibling_alive() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_millis(5),
        ..LivecellLimits::default()
    })
    .unwrap();
    let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let component_drops = drops.clone();
    runtime
        .page("/lease", move || DroppedPage(component_drops.clone()))
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime.mount("/lease", None, viewer.clone()).await.unwrap();
    let second = runtime
        .mount_in_session("/lease", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    let mut first_connection = connect_attached(&runtime, connect_message(&first), &viewer).await;
    let mut second_connect = connect_message(&second);
    second_connect.event_id = "connect-2".to_string();
    let mut second_connection = connect_attached(&runtime, second_connect, &viewer).await;
    runtime.disconnect(&second.session, &second.page);
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&second.session)
        .unwrap()
        .pages
        .get_mut(&second.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_millis(10);

    assert_eq!(
        runtime
            .push(
                "public:lease",
                Effect::Event {
                    name: "lease:test".to_string(),
                    payload: json!({}),
                },
            )
            .await
            .unwrap(),
        1
    );
    let first_push = first_connection.receiver.recv().await.unwrap();
    let second_push = second_connection.receiver.recv().await.unwrap();
    assert!(first_push.applies_to(&first.page));
    assert!(!second_push.applies_to(&second.page));
    // push 只摘除过期 page，组件释放排队给周期 sweep。
    assert_eq!(drops.load(Ordering::Acquire), 0);
    assert_eq!(runtime.stats().retiring_components, 1);
    assert_eq!(runtime.sweep_expired().await, 0);
    assert_eq!(drops.load(Ordering::Acquire), 1);
    assert_eq!(runtime.stats().retiring_components, 0);
    assert!(runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&first.page));
    assert!(!runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&second.page));
}

#[tokio::test]
async fn valid_query_refreshes_only_its_page_lease() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_secs(1),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/page", || Page).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/page", None, viewer.clone()).await.unwrap();
    let stale = Instant::now() - Duration::from_millis(500);
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&mounted.session)
        .unwrap()
        .pages
        .get_mut(&mounted.page)
        .unwrap()
        .last_seen = stale;
    let mut query = connect_message(&mounted);
    query.kind = ClientKind::Query;
    query.event_id = "query-1".to_string();
    query.calls = vec![crate::ComponentCall {
        method: "status".to_string(),
        params: Vec::new(),
        metadata: json!({}),
    }];
    assert_eq!(
        runtime.handle(query, &viewer).await.unwrap().returns,
        vec![json!("ok")]
    );
    let last_seen = runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get(&mounted.session)
        .unwrap()
        .pages
        .get(&mounted.page)
        .unwrap()
        .last_seen;
    assert!(last_seen > stale);
    assert_eq!(runtime.sweep_expired().await, 0);
}
