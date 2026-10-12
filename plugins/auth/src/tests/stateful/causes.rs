use crate::{
    AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, MemoryAuthStore,
    StoredAuthSession, UnavailableCause,
};
use kxed_core::access::{AccessError, Grants, GuardAccess, SharedGuardAccess};
use kxed_core::{ExposeSecret, Identity};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::dispatcher::DefaultGuard;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugin_auth")
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        visitor
            .0
            .insert("level".into(), event.metadata().level().to_string());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

struct Capture {
    logs: Logs,
    _default: DefaultGuard,
    _second: Dispatch,
}

// 只有一个 Dispatch 时 tracing-core 按注册线程缓存 callsite interest，并行测试先触发同一 callsite 会缓存成 never；
// 多保留一个 Dispatch 让 interest 按全部 Dispatch 计算。
fn capture() -> Capture {
    let second = Dispatch::new(Logs::default());
    let logs = Logs::default();
    let default = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    Capture {
        _default: default,
        logs,
        _second: second,
    }
}

impl Capture {
    /// 每条 `authentication unavailable` 日志的 (cause, detail)。
    fn causes(&self) -> Vec<(String, Option<String>)> {
        let events = self.logs.0.lock().unwrap();
        events
            .iter()
            .filter(|fields| {
                fields.get("message").map(String::as_str) == Some("authentication unavailable")
            })
            .map(|fields| {
                assert_eq!(fields["level"], "WARN", "{fields:?}");
                (fields["cause"].clone(), fields.get("detail").cloned())
            })
            .collect()
    }

    /// message 含 `needle` 的日志。
    fn containing(&self, needle: &str) -> Vec<Fields> {
        let events = self.logs.0.lock().unwrap();
        let matches = |fields: &&Fields| {
            let message = fields.get("message");
            message.is_some_and(|message| message.contains(needle))
        };
        events.iter().filter(matches).cloned().collect()
    }
}

struct HangingValidator;

impl AuthSessionValidator for HangingValidator {
    async fn valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        std::future::pending().await
    }
}

/// 503 对外不带原因，因此折叠成 Unavailable 的那一刻必须按闭集类别留下日志。
#[tokio::test]
async fn a_validator_timeout_answers_unavailable_and_logs_its_cause() {
    let capture = capture();
    let config = crate::StatefulAuthConfig {
        operation_timeout: Duration::from_secs(1),
        ..crate::StatefulAuthConfig::default()
    };
    let auth = super::validated(
        Arc::new(MemoryAuthStore::new(16).unwrap()),
        config,
        Arc::new(HangingValidator),
    );
    let result = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default()),
    )
    .await
    .unwrap();
    assert_eq!(result.err(), Some(AuthError::Unavailable));
    assert_eq!(
        capture.causes(),
        [("validator_timeout".to_string(), Some("user".to_string()))]
    );
}

/// 故障期间日志量不随请求量增长，但每次仍计数；同一窗口内另一类别照常写出，不被遮蔽。
#[test]
fn repeated_unavailable_errors_are_counted_but_logged_once_per_cause() {
    let capture = capture();
    let before = UnavailableCause::Entropy.count();
    for _ in 0..100 {
        assert_eq!(
            AuthError::unavailable_by(UnavailableCause::Entropy, "getrandom"),
            AuthError::Unavailable
        );
    }
    assert_eq!(
        AuthError::unavailable(UnavailableCause::Clock),
        AuthError::Unavailable
    );
    assert_eq!(UnavailableCause::Entropy.count() - before, 100);
    assert_eq!(
        capture.causes(),
        [
            ("entropy".to_string(), Some("getrandom".to_string())),
            ("clock".to_string(), None)
        ]
    );
    let metrics = crate::AuthMetrics::new(kxed_core::GuardName::new("user").unwrap(), []);
    let rendered = metrics.render_metrics();
    let line = format!(
        "kxed_auth_unavailable_total{{cause=\"entropy\"}} {}\n",
        UnavailableCause::Entropy.count()
    );
    assert!(rendered.contains(&line), "{rendered}");
}

/// 驱动错误原文会带出 SQL 片段、表名与约束键值，日志 detail 只写类别。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn a_database_error_logs_its_category_without_the_driver_text() {
    use crate::AuthStore;
    let capture = capture();
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = sea_orm::Database::connect(options).await.unwrap();
    let store = crate::SqlAuthStore::new(database.clone(), "causes")
        .await
        .unwrap();
    assert_eq!(
        store.load("missing", 0, false).await.err(),
        Some(AuthError::Unavailable)
    );
    assert_eq!(
        capture.causes(),
        [(
            "store_query".to_string(),
            Some("database code=1".to_string())
        )]
    );
    database.close().await.unwrap();
}

struct Staff;

impl GuardAccess for Staff {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::new(["admin"], ["report.view"])?)
    }
}

/// 缺省 `LoginOptions` 的 token 没有 abilities：账户的角色与权限全被收掉，403 不说原因，
/// 所以每个 guard 写一条指向 abilities 的 warn；`*` 的 token 取到整个账户，不写。
#[tokio::test]
async fn a_token_without_abilities_gets_no_grants_and_the_reason_is_logged_once() {
    let capture = capture();
    let store = MemoryAuthStore::new(16).unwrap();
    let auth = super::sessions(store, crate::StatefulAuthConfig::default());
    let whole = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let mut identities = Vec::new();
    for options in [LoginOptions::default(), whole] {
        let issued = auth
            .issue_token(AuthPrincipal::new("alice"), options)
            .await
            .unwrap();
        let token = issued.token.expose_secret();
        identities.push(auth.authenticate_token(token).await.unwrap());
    }
    let access = crate::scope::ScopedAccess::new(SharedGuardAccess::new(Staff), Arc::new(auth));

    for _ in 0..3 {
        let grants = access.grants(&identities[0]).await.unwrap();
        assert_eq!(grants, Grants::default());
    }
    assert!(access
        .grants(&identities[1])
        .await
        .unwrap()
        .has_role("admin"));
    let logged = capture.containing("token has no abilities");
    let [event] = logged.as_slice() else {
        panic!("expected one log for three checks: {logged:?}");
    };
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["guard"], "user");
    assert!(event["message"].contains("LoginOptions"), "{event:?}");
}

/// 签发时已校验主体，存储交回的记录组不成身份只能是记录损坏。
#[test]
fn a_stored_record_that_cannot_form_an_identity_logs_store_corrupt() {
    let capture = capture();
    let mut record = super::store::record('a', "alice", 1_000, 60);
    record.principal.subject = String::new();
    assert_eq!(record.identity().err(), Some(AuthError::Unavailable));
    let causes = capture.causes();
    assert!(
        matches!(causes.as_slice(), [(cause, Some(_))] if cause == "store_corrupt"),
        "{causes:?}"
    );
}
