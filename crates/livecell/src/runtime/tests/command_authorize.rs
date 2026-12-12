use super::session::message;
use super::*;
use crate::RenderSink;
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
    async fn authorize(&self, request: NavigationAuthorizeRequest<'_>) -> NavigationDecision {
        self.seen
            .lock()
            .unwrap()
            .push((request.path.to_string(), request.reason));
        match self.mode.load(Ordering::Acquire) {
            ALLOW => NavigationDecision::Allow,
            DENY => NavigationDecision::Deny,
            _ => NavigationDecision::Unavailable,
        }
    }
}

struct Desk {
    events: Arc<AtomicUsize>,
}

impl LiveComponent for Desk {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.events.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("desk");
    }

    async fn query(
        &self,
        _event: ComponentEvent,
        ctx: &mut crate::QueryCtx<'_>,
    ) -> crate::LiveResult {
        ctx.return_value(self.events.load(Ordering::Acquire));
        Ok(())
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
    runtime.set_navigation_authorizer(SwitchableAuthorizer {
        mode: mode.clone(),
        seen: seen.clone(),
    });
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
    assert_eq!(runtime.metrics_snapshot().navigation_unavailable_total, 1);
    assert_eq!(events.load(Ordering::Acquire), 1);

    // 撤权后 pagehide 仍能回收 page，Drop 不经路径裁决。
    mode.store(DENY, Ordering::Release);
    let checks = seen.lock().unwrap().len();
    runtime
        .handle(message(&mounted, ClientKind::Drop, "drop"), &viewer)
        .await
        .expect("a revoked viewer can still release its page");
    assert_eq!(runtime.metrics_snapshot().pages, 0);
    assert_eq!(seen.lock().unwrap().len(), checks);
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .all(|(path, reason)| path == "/desk" && *reason == AuthorizeReason::Command));
}
