use super::*;
use kxed_core::plugin::{AppState, PluginManager};
use kxed_core::{AppCtx, AppCtxAccess as _, ConfigLoader, ConfigSection};

struct Mailer(&'static str);

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
struct MailerConfig {
    host: String,
}

impl ConfigSection for MailerConfig {
    const NAMESPACE: &'static str = "task_mailer";

    fn defaults() -> serde_json::Value {
        serde_json::json!({"host": "localhost"})
    }
}

fn task_ctx(state: AppState, idempotency_key: Option<IdempotencyKey>) -> TaskCtx {
    TaskCtx {
        idempotency_key,
        app: AppCtx::new(state),
        ..TaskCtx::probe()
    }
}

#[test]
fn task_context_reads_the_same_state_and_config_as_its_app_context() {
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing().load().unwrap();
    manager.provide(config).unwrap();
    manager.provide(Mailer("smtp")).unwrap();
    let ctx = task_ctx(manager.app_state(), None);

    assert_eq!(ctx.require_state::<Mailer>().unwrap().0, "smtp");
    assert!(ctx.state::<String>().is_none());
    let missing = ctx.require_state::<String>().unwrap_err();
    assert_eq!(
        missing.status(),
        ctx.app().require_state::<String>().unwrap_err().status()
    );
    assert_eq!(missing.code(), Some("state_not_registered"));

    let config = ctx.config::<MailerConfig>().unwrap();
    assert_eq!(config.host, "localhost");
    assert_eq!(config, ctx.app().config::<MailerConfig>().unwrap());
}

#[test]
fn delivery_key_is_the_submitted_key_or_derived_from_the_task_id() {
    let keyed = task_ctx(
        AppState::default(),
        Some(IdempotencyKey::new("order-7").unwrap()),
    );
    assert_eq!(keyed.delivery_key().as_str(), "order-7");

    let mut first = task_ctx(AppState::default(), None);
    let derived = first.delivery_key();
    assert_eq!(derived.as_str(), format!("task-{}", first.id()));
    first.attempt = 3;
    assert_eq!(first.delivery_key(), derived);
}

#[tokio::test]
async fn drain_signal_is_decoupled_from_business_cancellation() {
    let drain = CancellationToken::new();
    let ctx = TaskCtx {
        drain: drain.clone(),
        ..TaskCtx::probe()
    };
    assert!(!ctx.is_cancelled());
    assert!(!ctx.is_draining());

    ctx.cancellation.cancel();
    assert!(ctx.is_cancelled());
    assert!(
        !ctx.is_draining(),
        "business cancel must never trigger drain_token"
    );

    let token = ctx.drain_token();
    assert!(!token.is_cancelled());
    drain.cancel();
    assert!(ctx.is_draining());
    assert!(token.is_cancelled());
}

#[tokio::test]
async fn yield_for_handoff_without_attempt_control_matches_checkpoint_refusal() {
    let ctx = TaskCtx::probe();
    let expected: kxed_core::AppErr = ctx.checkpoint(&1u32).await.unwrap_err().into();
    let actual = ctx.yield_for_handoff(&1u32).await;
    assert_eq!(actual.status(), expected.status());
    assert_eq!(actual.code(), expected.code());
}
