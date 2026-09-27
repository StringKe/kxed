use crate::{
    AuthError, AuthFuture, AuthPrincipal, AuthSessionValidator, LoginOptions, MemoryAuthStore,
    StoredAuthSession,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::WARN
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        self.0.lock().unwrap().push(message.0);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

struct HangingValidator;

impl AuthSessionValidator for HangingValidator {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(std::future::pending())
    }
}

/// 503 对外不带原因，因此折叠成 Unavailable 的那一刻必须留下可定位的日志。
#[tokio::test]
async fn a_validator_timeout_answers_unavailable_and_logs_its_cause() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let config = crate::StatefulAuthConfig {
        operation_timeout_seconds: 1,
        ..crate::StatefulAuthConfig::default()
    };
    let auth = super::sessions(Arc::new(MemoryAuthStore::new(16).unwrap()), config)
        .with_validator(Arc::new(HangingValidator));
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default()),
    )
    .await
    .unwrap();
    assert_eq!(result.err(), Some(AuthError::Unavailable));
    let warnings = warnings.0.lock().unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("validator timed out")),
        "{warnings:?}"
    );
}
