//! 模拟登录：准入经 `Policy<AuthPrincipal>`，无权 403，审计操作者是真实操作者，目标或操作者改密、撤销后模拟会话失效，模拟会话不能再模拟。

use crate::{
    AuthError, AuthEvent, AuthObserver, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    AuthSessions, LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::access::{Decision, Grants, Policy, PolicyRegistry};
use kxed_core::audit::{current_actor, within_request, Actor};
use kxed_core::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, Identity, RequestContext};
use kxed_plugin_session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// 只有 `root` 能模拟别人。
struct OnlyRoot;

impl Policy<AuthPrincipal> for OnlyRoot {
    async fn check(&self, who: &Identity, _: &Grants, action: &str, _: &AuthPrincipal) -> Decision {
        (action == "impersonate" && who.subject() == "root").into()
    }
}

struct Policies;

impl Plugin for Policies {
    fn declare(&self, _: &mut PluginDeclaration) {}

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let mut registry = PolicyRegistry::new();
        assert!(registry.register::<AuthPrincipal>(OnlyRoot));
        ctx.provide(registry)?;
        Ok(())
    }
}

/// 每个账户当前的安全戳，缺省是 `0`；改密换戳后旧戳签出的记录失效。
#[derive(Default)]
struct Stamps(Mutex<HashMap<String, String>>);

impl Stamps {
    fn restamp(&self, subject: &str) {
        let mut stamps = self.0.lock().unwrap();
        stamps.insert(subject.to_owned(), "1".to_owned());
    }

    fn principal(&self, subject: &str) -> AuthPrincipal {
        let stamps = self.0.lock().unwrap();
        let stamp = stamps
            .get(subject)
            .cloned()
            .unwrap_or_else(|| "0".to_owned());
        AuthPrincipal::new(subject).with_security_stamp(stamp)
    }
}

impl AuthSessionValidator for Arc<Stamps> {
    async fn is_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        let current = self.principal(&record.principal.subject).security_stamp;
        Ok(record.principal.security_stamp == current)
    }
}

struct Events(mpsc::UnboundedSender<AuthEvent>);

impl AuthObserver for Events {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let _ = self.0.send(event.clone());
        Ok(())
    }
}

struct Fixture {
    running: RunningPluginHarness,
    auth: Arc<AuthSessions>,
    stamps: Arc<Stamps>,
    records: Arc<SessionRecords>,
    events: mpsc::UnboundedReceiver<AuthEvent>,
}

impl Fixture {
    async fn new() -> Self {
        let stamps = Arc::new(Stamps::default());
        let cookies = MemorySessionStore::new(64, 64);
        let (sender, events) = mpsc::unbounded_channel();
        let running = PluginHarness::new()
            .config_override("audit.actor_id_type", "varchar")
            .config_override("auth.default_policy", "anonymous")
            .plugin(SessionPlugin::backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(MemoryAuthStore::new(64).unwrap(), stamps.clone())
                    .with_sessions()
                    .with_observer(Events(sender)),
            )
            .plugin(Policies)
            .boot()
            .await
            .unwrap();
        let auth = running.state::<AuthSessions>().unwrap();
        let records = Arc::new(SessionRecords::new(cookies));
        Self {
            running,
            auth,
            stamps,
            records,
            events,
        }
    }

    async fn signed_in(&self, subject: &str) -> Session {
        let session = Session::new(None, self.records.clone(), None);
        let principal = self.stamps.principal(subject);
        self.auth
            .login(&session, principal, LoginOptions::default())
            .await
            .unwrap();
        self.next_request(&session)
    }

    /// 浏览器带着同一个 cookie 发来的下一个请求。
    fn next_request(&self, session: &Session) -> Session {
        Session::new(session.id(), self.records.clone(), None)
    }

    async fn identity(&self, session: &Session) -> Option<Identity> {
        self.auth.authenticate_session(session).await.unwrap()
    }

    /// 这个 cookie 上的请求作用域，审计操作者与 handler 里一样从它的身份推出。
    async fn request(&self, session: &Session) -> RequestContext {
        let request = RequestContext::new("request", self.running.app_state());
        let identity = self.identity(session).await.expect("signed in");
        request.set_identity(Arc::new(identity)).unwrap();
        request
    }

    async fn impersonate(&self, session: &Session, target: &str) -> Result<Session, AppErr> {
        let request = self.request(session).await;
        let ctx = AppCtx::with_request(request.clone());
        let target = self.stamps.principal(target);
        let impersonated = self.auth.impersonate(&ctx, session, target);
        within_request(request, impersonated).await?;
        Ok(self.next_request(session))
    }

    async fn logged_in(&mut self) -> AuthEvent {
        loop {
            let event = tokio::time::timeout(EVENT_LIMIT, self.events.recv()).await;
            let event = event.unwrap().unwrap();
            if event.action() == "login" {
                return event;
            }
        }
    }
}

fn refused(result: Result<Session, AppErr>) -> (u16, String) {
    let error = result.err().expect("impersonation is refused");
    (
        error.status().as_u16(),
        error.code().unwrap_or_default().to_owned(),
    )
}

#[tokio::test]
async fn impersonating_switches_the_cookie_and_records_the_real_operator() {
    let mut fixture = Fixture::new().await;
    let root = fixture.signed_in("root").await;
    assert_eq!(fixture.logged_in().await.subject(), Some("root"));
    let acting = fixture.impersonate(&root, "alice").await.unwrap();
    let identity = fixture.identity(&acting).await.unwrap();
    assert_eq!(identity.subject(), "alice");
    assert_eq!(identity.impersonator().map(Identity::subject), Some("root"));
    let sessions = fixture.auth.sessions("alice").await.unwrap();
    assert_eq!(sessions[0].impersonator.as_deref(), Some("root"));
    assert!(fixture.auth.sessions("root").await.unwrap().is_empty());

    let operator = Actor::new("user", "root").unwrap();
    let event = fixture.logged_in().await;
    assert_eq!((event.subject(), event.actor()), (Some("alice"), &operator));
    let request = fixture.request(&acting).await;
    let actor = within_request(request.clone(), async { current_actor() }).await;
    assert_eq!(actor, operator);

    let stop = fixture.auth.stop_impersonating(&acting);
    let back = within_request(request, stop).await.unwrap();
    let event = fixture.logged_in().await;
    assert_eq!((event.subject(), event.actor()), (Some("root"), &operator));
    assert_eq!((back.subject.as_str(), back.impersonator), ("root", None));
    let restored = fixture.next_request(&acting);
    let identity = fixture.identity(&restored).await.unwrap();
    assert_eq!(
        (identity.subject(), identity.impersonator()),
        ("root", None)
    );
    assert!(fixture.auth.sessions("alice").await.unwrap().is_empty());
    let stopped = fixture.auth.stop_impersonating(&restored).await;
    assert_eq!(stopped.map(|_| ()), Err(AuthError::Invalid));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_the_policy_or_from_an_impersonated_session_it_is_403() {
    let mut fixture = Fixture::new().await;
    let mallory = fixture.signed_in("mallory").await;
    let denied = (403, "auth_impersonation_denied".to_owned());
    assert_eq!(
        refused(fixture.impersonate(&mallory, "alice").await),
        denied
    );
    assert_eq!(
        fixture.identity(&mallory).await.unwrap().subject(),
        "mallory"
    );

    let root = fixture.signed_in("root").await;
    assert_eq!(refused(fixture.impersonate(&root, "root").await), denied);
    let acting = fixture.impersonate(&root, "alice").await.unwrap();
    assert_eq!(refused(fixture.impersonate(&acting, "bob").await), denied);
    assert_eq!(fixture.identity(&acting).await.unwrap().subject(), "alice");
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_restamped_or_revoked_target_or_operator_ends_the_impersonation() {
    let mut fixture = Fixture::new().await;
    let root = fixture.signed_in("root").await;
    let acting = fixture.impersonate(&root, "alice").await.unwrap();
    fixture.stamps.restamp("alice");
    assert!(fixture.identity(&acting).await.is_none());

    let root = fixture.signed_in("root").await;
    let acting = fixture.impersonate(&root, "bob").await.unwrap();
    fixture.auth.revoke("bob", RevokeScope::All).await.unwrap();
    assert!(fixture.identity(&acting).await.is_none());

    let root = fixture.signed_in("root").await;
    let acting = fixture.impersonate(&root, "carol").await.unwrap();
    fixture.stamps.restamp("root");
    assert!(fixture.identity(&acting).await.is_none());
    let stopped = fixture.auth.stop_impersonating(&acting).await;
    assert_eq!(stopped.map(|_| ()), Err(AuthError::Unauthorized));
    fixture.running.shutdown().await.unwrap();
}

/// 升级前写入的记录没有 `remember` 与 `impersonator`，读回为 false 与 `None`。
#[test]
fn a_record_written_before_impersonation_reads_back() {
    let record = StoredAuthSession {
        info: crate::AuthSessionInfo {
            id: "a".repeat(32),
            guard: kxed_core::GuardName::new("user").unwrap(),
            subject: "alice".into(),
            tenant: None,
            kind: crate::AuthKind::Session,
            device: String::new(),
            abilities: vec!["*".into()],
            created_at: 1_000,
            expires_at: 1_060,
            last_seen_at: 1_000,
            idle_secs: 0,
            remember: false,
            impersonator: None,
        },
        principal: AuthPrincipal::new("alice"),
        token_hash: None,
        cookie_id: None,
    };
    let mut json = serde_json::to_value(&record).unwrap();
    let info = json["info"].as_object_mut().unwrap();
    info.remove("remember");
    info.remove("impersonator");
    assert!(json["principal"].get("impersonator").is_none());
    let read: StoredAuthSession = serde_json::from_value(json).unwrap();
    assert_eq!((read.info.remember, read.info.impersonator), (false, None));
    assert!(read.principal.impersonator.is_none());
}
