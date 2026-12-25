//! 模拟登录：准入经 `Policy<AuthPrincipal>`，无权 403，审计操作者是真实操作者，目标或操作者改密、撤销后模拟会话失效，模拟会话不能再模拟。

use crate::auth::{
    AuthError, AuthEvent, AuthObserver, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    AuthSessions, AuthStore, LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use kxed_core::audit::{Actor, current_actor, within_request};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed_core::http::Extensions;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, ClientIp, Identity, RequestContext};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

mod principal_type;
mod revocation;

/// 只有 `root` 能模拟别人。
struct OnlyRoot;

impl Authorizer for OnlyRoot {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.action == "Auth::Action::\"Impersonate\"" && request.principal.id() == "root"
            {
                Ok(AuthzDecision::allow(vec!["only-root".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::DenyAll) })
    }
}

/// 每个账户当前的安全戳，缺省为 `0`；改密轮换安全戳后先前安全戳签出的记录即失效。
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
        Self::with_store(MemoryAuthStore::new(64).unwrap()).await
    }

    async fn with_store(store: impl AuthStore) -> Self {
        let stamps = Arc::new(Stamps::default());
        let cookies = MemorySessionStore::new(64, 64);
        let (sender, events) = mpsc::unbounded_channel();
        let running = PluginHarness::new()
            .config_override("audit.actor_id_type", "varchar")
            .config_override("auth.default_policy", "anonymous")
            .plugin(SessionPlugin::backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(store, stamps.clone())
                    .with_sessions()
                    .with_observer(Events(sender))
                    .with_authorizer(Arc::new(OnlyRoot)),
            )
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
        self.signed_in_with(subject, LoginOptions::default()).await
    }

    async fn signed_in_with(&self, subject: &str, options: LoginOptions) -> Session {
        let session = Session::new(None, self.records.clone(), None);
        let principal = self.stamps.principal(subject);
        self.auth.login(&session, principal, options).await.unwrap();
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
    let error = result.expect_err("impersonation is refused");
    (
        error.status().as_u16(),
        error.code().unwrap_or_default().to_owned(),
    )
}

#[tokio::test]
async fn impersonating_switches_the_cookie_and_records_the_real_operator() {
    let mut fixture = Fixture::new().await;
    let remembered = LoginOptions {
        remember: true,
        ..LoginOptions::default()
    };
    let root = fixture.signed_in_with("root", remembered).await;
    assert_eq!(fixture.logged_in().await.subject(), Some("root"));
    let acting = fixture.impersonate(&root, "alice").await.unwrap();
    let identity = fixture.identity(&acting).await.unwrap();
    assert_eq!(identity.subject(), "alice");
    assert_eq!(identity.impersonator().map(Identity::subject), Some("root"));
    let sessions = fixture.auth.sessions("alice").await.unwrap();
    assert_eq!(sessions[0].impersonator.as_deref(), Some("root"));
    let parked = fixture.auth.sessions("root").await.unwrap();
    assert_eq!(
        parked.len(),
        1,
        "the operator's own record is parked, not revoked"
    );

    let operator = Actor::new("user", "root").unwrap();
    let event = fixture.logged_in().await;
    assert_eq!((event.subject(), event.actor()), (Some("alice"), &operator));
    let request = fixture.request(&acting).await;
    let actor = within_request(request.clone(), async { current_actor() }).await;
    assert_eq!(actor.entity_id(), Some("alice"));
    assert_eq!(
        actor.impersonator().map(|u| u.id()),
        Some("root"),
        "双主体审计保留被模拟目标与真实操作者"
    );

    let stop = fixture.auth.stop_impersonating(&acting);
    let back = within_request(request, stop).await.unwrap();
    let event = fixture.logged_in().await;
    assert_eq!(event.subject(), Some("root"));
    assert_eq!(event.actor().impersonator().map(|u| u.id()), Some("root"));
    // 活动续期只动 last_seen_at；记录、期限与「记住我」都是进入模拟之前那一条。
    let kept =
        |info: &crate::auth::AuthSessionInfo| (info.id.clone(), info.expires_at, info.remember);
    assert_eq!(
        kept(&back),
        kept(&parked[0]),
        "stopping rebinds the parked record"
    );
    let restored = fixture.next_request(&acting);
    let identity = fixture.identity(&restored).await.unwrap();
    assert_eq!(
        (identity.subject(), identity.impersonator()),
        ("root", None)
    );
    assert!(fixture.auth.sessions("alice").await.unwrap().is_empty());
    let after = fixture.auth.sessions("root").await.unwrap();
    assert_eq!(
        after.iter().map(kept).collect::<Vec<_>>(),
        [kept(&parked[0])]
    );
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

/// 换租户与模拟登录沿用原记录的登录来源，不取这次请求的地址：`ip` 与 `user_agent` 始终出自同一次登录。
#[tokio::test]
async fn tenant_switch_and_impersonation_keep_the_original_sign_in_source() {
    let mut fixture = Fixture::new().await;
    let signed_in_from: IpAddr = "203.0.113.7".parse().unwrap();
    let source = LoginOptions {
        ip: Some(signed_in_from),
        user_agent: Some("Browser/1".to_owned()),
        ..LoginOptions::default()
    };
    let root = fixture.signed_in_with("root", source).await;
    let expected = (Some(signed_in_from), Some("Browser/1".to_owned()));
    let source_of = |info: &crate::auth::AuthSessionInfo| (info.ip, info.user_agent.clone());
    fixture
        .auth
        .change_session_tenant(&root, Some("ops".to_owned()))
        .await
        .unwrap();
    let switched = fixture.auth.sessions("root").await.unwrap();
    assert_eq!(
        switched.iter().map(source_of).collect::<Vec<_>>(),
        std::slice::from_ref(&expected)
    );

    let root = fixture.next_request(&root);
    let request = fixture.request(&root).await;
    let mut extensions = Extensions::new();
    extensions.insert(request.clone());
    extensions.insert(ClientIp("198.51.100.9".parse().unwrap()));
    let ctx = AppCtx::from_extensions(&extensions).unwrap();
    assert_ne!(ctx.client_ip(), Some(signed_in_from));
    let target = fixture.stamps.principal("alice");
    within_request(request, fixture.auth.impersonate(&ctx, &root, target))
        .await
        .unwrap();
    let acting = fixture.auth.sessions("alice").await.unwrap();
    assert_eq!(acting.iter().map(source_of).collect::<Vec<_>>(), [expected]);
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
