use super::*;
use crate::{Html, LiveError};
use serde_json::json;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct Inbox;

impl LiveComponent for Inbox {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe("inbox.alice");
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::dangerously_from_raw("<div></div>")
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

/// 存储里被撤销的 subject；读它要经过一次 await，与查库的回调同形。
#[derive(Clone, Default)]
struct RevokedStore(Arc<tokio::sync::Mutex<HashSet<String>>>);

impl RevokedStore {
    async fn is_revoked(&self, subject: &str) -> bool {
        tokio::task::yield_now().await;
        self.0.lock().await.contains(subject)
    }
}

#[tokio::test]
async fn topic_auth_rechecks_the_store_on_every_reconnect() {
    let store = RevokedStore::default();
    let lookup = store.clone();
    let runtime = LivecellRuntime::default();
    runtime.set_topic_authorizer(crate::TopicAuthorizer::new(
        move |viewer: Viewer, topic: String| {
            let lookup = lookup.clone();
            async move {
                let Some(subject) = viewer.subject() else {
                    return Ok(false);
                };
                Ok(topic == format!("inbox.{subject}") && !lookup.is_revoked(subject).await)
            }
        },
    ));
    runtime.page("/inbox", || Inbox).unwrap();
    let alice = Viewer::authenticated("alice");
    let mounted = runtime.mount("/inbox", None, alice.clone()).await.unwrap();
    assert!(runtime
        .connect(connect_message(&mounted), &alice)
        .await
        .is_ok());

    store.0.lock().await.insert("alice".to_owned());
    assert!(matches!(
        runtime.connect(connect_message(&mounted), &alice).await,
        Err(RuntimeError::Unauthorized)
    ));
    assert!(matches!(
        runtime.mount("/inbox", None, alice).await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn topic_auth_on_reconnect_runs_outside_the_page_lock() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let reconnecting = Arc::new(AtomicBool::new(false));
    let runtime = LivecellRuntime::default();
    let (signal, gate, armed) = (entered.clone(), release.clone(), reconnecting.clone());
    runtime.set_topic_authorizer(crate::TopicAuthorizer::new(move |_, _| {
        let (signal, gate, armed) = (signal.clone(), gate.clone(), armed.clone());
        async move {
            if armed.load(Ordering::Acquire) {
                signal.notify_one();
                gate.notified().await;
            }
            Ok(true)
        }
    }));
    runtime.page("/inbox", || Inbox).unwrap();
    let alice = Viewer::authenticated("alice");
    let mounted = runtime.mount("/inbox", None, alice.clone()).await.unwrap();

    reconnecting.store(true, Ordering::Release);
    let connecting = {
        let (runtime, message) = (runtime.clone(), connect_message(&mounted));
        tokio::spawn(async move { runtime.connect(message, &alice).await })
    };
    entered.notified().await;
    let cell = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(&mounted.page)
        .cloned()
        .expect("the page is registered");
    let shared = cell.shared();
    assert!(
        shared.try_lock().is_ok(),
        "the page lock is free while the authorizer awaits"
    );
    release.notify_one();
    assert!(connecting.await.unwrap().is_ok());
}

#[tokio::test]
async fn topic_auth_errors_and_panics_deny_the_subscription() {
    let runtime = LivecellRuntime::default();
    runtime.page("/inbox", || Inbox).unwrap();
    runtime.set_topic_authorizer(crate::TopicAuthorizer::new(|_, _| async {
        Err(LiveError::internal("account store is down"))
    }));
    assert!(matches!(
        runtime
            .mount("/inbox", None, Viewer::authenticated("alice"))
            .await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
    runtime.set_topic_authorizer(crate::TopicAuthorizer::new(
        |viewer: Viewer, _: String| async move {
            if viewer.is_authenticated() {
                panic!("the topic authorizer panics on purpose");
            }
            Ok(false)
        },
    ));
    assert!(matches!(
        runtime
            .mount("/inbox", None, Viewer::authenticated("alice"))
            .await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
}
