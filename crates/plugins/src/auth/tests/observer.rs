//! `AuthPlugin::with_observer`：每类事件各发一次且不带凭据，观察者在有界队列后面异步执行，慢观察者不拖住登录，队列满了丢弃并计数。

use super::stateful::accepting;
use crate::auth::{
    AuthError, AuthEvent, AuthMetrics, AuthObserver, AuthPlugin, AuthPrincipal,
    AuthSessionValidator, AuthSessions, LoginOptions, MemoryAuthStore, RevokeScope,
    StoredAuthSession,
};
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use kxed_core::audit::Actor;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppErr, ExposeSecret};
use std::sync::Arc;
use tokio::sync::{mpsc, Semaphore};

/// 把收到的事件转给测试；`release` 没有许可时观察者停在里面不返回。
struct Recorder {
    seen: mpsc::UnboundedSender<AuthEvent>,
    release: Arc<Semaphore>,
}

impl AuthObserver for Recorder {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let _ = self.seen.send(event.clone());
        self.release.acquire().await.unwrap().forget();
        Err(AppErr::internal("an observer failure is only logged"))
    }
}

/// subject `mallory` 的账户已停用。
struct NoMallory;

impl AuthSessionValidator for NoMallory {
    async fn is_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(record.principal.subject != "mallory")
    }
}

struct Observed {
    running: RunningPluginHarness,
    auth: Arc<AuthSessions>,
    seen: mpsc::UnboundedReceiver<AuthEvent>,
    release: Arc<Semaphore>,
    records: Arc<SessionRecords>,
}

async fn observed(validator: impl AuthSessionValidator, permits: usize) -> Observed {
    let (sender, seen) = mpsc::unbounded_channel();
    let release = Arc::new(Semaphore::new(permits));
    let recorder = Recorder {
        seen: sender,
        release: release.clone(),
    };
    let cookies = MemorySessionStore::new(64, 64);
    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), validator)
                .with_sessions()
                .with_observer(recorder),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    Observed {
        running,
        auth,
        seen,
        release,
        records: Arc::new(SessionRecords::new(cookies)),
    }
}

async fn next(seen: &mut mpsc::UnboundedReceiver<AuthEvent>) -> AuthEvent {
    tokio::time::timeout(EVENT_LIMIT, seen.recv())
        .await
        .expect("the observer receives the event")
        .unwrap()
}

#[tokio::test]
async fn each_outcome_reaches_the_observer_once_without_credentials() {
    let mut fixture = observed(NoMallory, 64).await;
    let auth = fixture.auth.clone();
    let session = Session::new(None, fixture.records.clone(), None);
    let signed_in = auth
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let token = auth
        .issue_token(
            AuthPrincipal::new("bob").with_tenant("acme"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let refused = auth.issue_token(AuthPrincipal::new("mallory"), LoginOptions::default());
    assert_eq!(refused.await.map(|_| ()), Err(AuthError::Unauthorized));
    auth.logout(&session).await.unwrap();
    assert_eq!(auth.revoke("bob", RevokeScope::All).await.unwrap(), 1);
    assert_eq!(auth.revoke("bob", RevokeScope::All).await.unwrap(), 0);

    let mut events = Vec::new();
    for _ in 0..5 {
        events.push(next(&mut fixture.seen).await);
    }
    let alice = Actor::new("user", "alice").unwrap();
    let bob = Actor::new("user", "bob").unwrap();
    let user = || kxed_core::GuardName::new("user").unwrap();
    assert_eq!(
        events,
        [
            AuthEvent::LoggedIn {
                guard: user(),
                subject: "alice".into(),
                tenant: None,
                remember: false,
                actor: alice,
            },
            AuthEvent::TokenIssued {
                guard: user(),
                subject: "bob".into(),
                tenant: Some("acme".into()),
                device: String::new(),
                actor: bob,
            },
            AuthEvent::LoginFailed {
                guard: user(),
                subject: Some("mallory".into()),
                actor: Actor::system(),
            },
            AuthEvent::LoggedOut {
                guard: user(),
                subject: "alice".into(),
                actor: Actor::system(),
            },
            AuthEvent::Revoked {
                guard: user(),
                subject: "bob".into(),
                revoked: 1,
                actor: Actor::system(),
            },
        ]
    );
    let shown = format!("{events:?}");
    for secret in [
        token.token.expose_secret(),
        &token.session.id,
        &signed_in.id,
    ] {
        assert!(
            !shown.contains(secret),
            "events carry no credential: {shown}"
        );
    }
    assert!(
        fixture.seen.try_recv().is_err(),
        "a revoke of nothing is not an event"
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_slow_observer_does_not_hold_up_sign_in_and_a_full_queue_drops() {
    let mut fixture = observed(NoMallory, 0).await;
    let auth = fixture.auth.clone();
    let principal = || AuthPrincipal::new("mallory");
    let refused = auth.issue_token(principal(), LoginOptions::default()).await;
    assert_eq!(refused.map(|_| ()), Err(AuthError::Unauthorized));
    let first = next(&mut fixture.seen).await;
    assert_eq!(first.action(), "login_failed");

    let dropped = AuthMetrics::observer_drop_total();
    let queued = crate::auth::observer::AUTH_EVENT_QUEUE + 8;
    for _ in 0..queued {
        let refused = auth.issue_token(principal(), LoginOptions::default()).await;
        assert_eq!(refused.map(|_| ()), Err(AuthError::Unauthorized));
    }
    assert!(
        fixture.seen.try_recv().is_err(),
        "the observer is still inside the first event"
    );
    assert!(AuthMetrics::observer_drop_total() >= dropped + 8);

    fixture.release.add_permits(2);
    let second = next(&mut fixture.seen).await;
    assert_eq!(second.subject(), Some("mallory"));
    fixture.running.shutdown().await.unwrap();
}

/// 观察者 panic 只写 warn：分发 task 不退出，后面的事件照常送达，plugin 仍然就绪。
#[tokio::test]
async fn a_panicking_observer_does_not_stop_the_dispatch() {
    struct Fragile(mpsc::UnboundedSender<String>);
    impl AuthObserver for Fragile {
        async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
            let subject = event.subject().unwrap_or_default().to_owned();
            assert_ne!(subject, "mallory", "observer bug");
            let _ = self.0.send(subject);
            Ok(())
        }
    }
    let (sender, mut seen) = mpsc::unbounded_channel();
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(4).unwrap(), accepting())
                .with_observer(Fragile(sender)),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    for subject in ["mallory", "alice"] {
        let principal = AuthPrincipal::new(subject);
        auth.issue_token(principal, LoginOptions::default())
            .await
            .unwrap();
    }
    let delivered = tokio::time::timeout(EVENT_LIMIT, seen.recv())
        .await
        .unwrap();
    assert_eq!(delivered.as_deref(), Some("alice"));
    assert!(running.readiness().is_ready(), "the plugin stays healthy");
    running.shutdown().await.unwrap();
}

/// 观察者以事件的操作者运行：登录成功的事件里，它看到的 `current_actor()` 是登录的账户。
#[tokio::test]
async fn the_observer_runs_as_the_event_actor() {
    struct Acting(mpsc::UnboundedSender<Actor>);
    impl AuthObserver for Acting {
        async fn observe(&self, _: &AuthEvent) -> Result<(), AppErr> {
            let _ = self.0.send(kxed_core::audit::current_actor());
            Ok(())
        }
    }
    let (sender, mut actors) = mpsc::unbounded_channel();
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(4).unwrap(), accepting())
                .with_observer(Acting(sender)),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    let actor = tokio::time::timeout(EVENT_LIMIT, actors.recv())
        .await
        .unwrap();
    assert_eq!(actor, Some(Actor::new("user", "alice").unwrap()));
    running.shutdown().await.unwrap();
}
