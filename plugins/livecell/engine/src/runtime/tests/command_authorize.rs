use super::session::message;
use super::*;
use crate::{ComponentFuture, Html};
use std::sync::atomic::{AtomicU8, AtomicUsize};

const ALLOW: u8 = 0;
const DENY: u8 = 1;
const UNAVAILABLE: u8 = 2;

/// 宿主撤权的最小复刻：裁决结果可在页面打开后切换，并记下每次裁决的路径与位置。
struct SwitchableAuthorizer {
    mode: Arc<AtomicU8>,
    seen: Arc<Mutex<Vec<(String, AuthorizeReason)>>>,
}

impl NavigationAuthorizer for SwitchableAuthorizer {
    fn authorize<'a>(
        &'a self,
        request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a> {
        self.seen
            .lock()
            .unwrap()
            .push((request.path.to_string(), request.reason));
        let decision = match self.mode.load(Ordering::Acquire) {
            ALLOW => NavigationDecision::Allow,
            DENY => NavigationDecision::Deny,
            _ => NavigationDecision::Unavailable,
        };
        Box::pin(async move { decision })
    }
}

struct Desk {
    events: Arc<AtomicUsize>,
}

impl LiveComponent for Desk {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.events.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("desk")
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        context: &'a mut crate::QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        context.return_value(self.events.load(Ordering::Acquire));
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn commands_on_an_open_page_are_reauthorized_against_its_path() {
    let runtime = LivecellRuntime::default();
    let events = Arc::new(AtomicUsize::new(0));
    let probe = events.clone();
    runtime
        .page("/desk", move || Desk {
            events: probe.clone(),
        })
        .unwrap();
    let mode = Arc::new(AtomicU8::new(ALLOW));
    let seen = Arc::new(Mutex::new(Vec::new()));
    runtime.navigation_authorizer(Arc::new(SwitchableAuthorizer {
        mode: mode.clone(),
        seen: seen.clone(),
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/desk", Some("tab=1"), viewer.clone())
        .await
        .unwrap();
    let allowed = runtime
        .handle(message(&mounted, ClientKind::Event, "save"), &viewer)
        .await
        .unwrap();
    assert_eq!(allowed.revision, 1);
    assert_eq!(events.load(Ordering::Acquire), 1);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("/desk".to_string(), AuthorizeReason::Command)]
    );

    mode.store(DENY, Ordering::Release);
    let mut event = message(&mounted, ClientKind::Event, "save-again");
    event.revision = 1;
    assert_eq!(
        runtime.handle(event, &viewer).await,
        Err(RuntimeError::Forbidden)
    );
    let mut query = message(&mounted, ClientKind::Event, "count");
    query.kind = ClientKind::Query;
    query.revision = 1;
    assert_eq!(
        runtime.handle(query, &viewer).await,
        Err(RuntimeError::Forbidden)
    );
    assert_eq!(events.load(Ordering::Acquire), 1);

    mode.store(UNAVAILABLE, Ordering::Release);
    let mut event = message(&mounted, ClientKind::Event, "save-later");
    event.revision = 1;
    assert_eq!(
        runtime.handle(event, &viewer).await,
        Err(RuntimeError::Busy {
            resource: "navigation authorization"
        })
    );
    assert_eq!(runtime.stats().navigation_unavailable, 1);
    assert_eq!(events.load(Ordering::Acquire), 1);

    // 撤权后 pagehide 仍能回收 page，Drop 不经路径裁决。
    mode.store(DENY, Ordering::Release);
    let checks = seen.lock().unwrap().len();
    runtime
        .handle(message(&mounted, ClientKind::Drop, "drop"), &viewer)
        .await
        .expect("a revoked viewer can still release its page");
    assert_eq!(runtime.stats().pages, 0);
    assert_eq!(seen.lock().unwrap().len(), checks);
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .all(|(path, reason)| path == "/desk" && *reason == AuthorizeReason::Command));
}
