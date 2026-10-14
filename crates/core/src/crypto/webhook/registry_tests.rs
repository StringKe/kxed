use super::tests::{configured, deliver_to, BODY};
use super::*;
use crate::crypto::AppCtxCrypto;
use crate::StatusCode;
use std::sync::Mutex;
use tracing::field::{Field, Visit};

struct Listed;

impl WebhookSource for Listed {
    const NAME: &'static str = "listed_probe";
}

struct Unlisted;

impl WebhookSource for Unlisted {
    const NAME: &'static str = "unlisted_probe";
}

struct UnlistedHook;

impl WebhookSource for UnlistedHook {
    const NAME: &'static str = "unlisted_hook_probe";
}

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

struct Capture(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Capture {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "kxed::webhook"
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        self.0.lock().unwrap().push(message.0);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// 没经 `App::webhook::<S>()` 登记的来源照常可用，每个来源每进程 warn 一次并给出写法；登记过的来源与没有登记表的上下文不提示。
#[tokio::test]
async fn unregistered_sources_warn_once_per_process_and_still_work() {
    let secrets = [
        ("webhooks.listed_probe.secret", "listed"),
        ("webhooks.unlisted_probe.secret", "unlisted"),
        ("webhooks.unlisted_hook_probe.secret", "hook"),
    ];
    let ctx = configured(&secrets);
    ctx.app_state()
        .insert("kxed", WebhookSources::new([Listed::NAME]))
        .unwrap();
    let harness = configured(&secrets);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(Capture(seen.clone()));
    crate::testing::pin_callsite_interest();

    harness.webhook::<Unlisted>().unwrap();
    ctx.webhook::<Listed>().unwrap();
    assert!(seen.lock().unwrap().is_empty(), "{seen:?}");
    ctx.webhook::<Unlisted>().unwrap();
    ctx.webhook::<Unlisted>().unwrap();
    let sender = Webhook::new(WebhookScheme::Kxed, "hook").unwrap();
    for _ in 0..2 {
        assert_eq!(
            deliver_to::<UnlistedHook>(&ctx, sender.sign(BODY), BODY).await,
            (StatusCode::OK, "invoice.paid".to_owned())
        );
    }

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].contains("webhooks.unlisted_probe"), "{seen:?}");
    assert!(seen[0].contains("`.webhook::<Unlisted>()`"), "{seen:?}");
    assert!(seen[1].contains("`.webhook::<UnlistedHook>()`"), "{seen:?}");
}
