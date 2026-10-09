use kxed::app::{AppCtxAccess as _, Running};
use kxed::config::{ConfigError, ConfigLoader, ConfigSection};
use kxed::serde::Deserialize;
use kxed::App;
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Debug)]
struct Captured {
    target: String,
    level: Level,
    fields: HashMap<String, String>,
}

#[derive(Clone, Default)]
struct Capture {
    events: Arc<Mutex<Vec<Captured>>>,
}

impl Capture {
    fn find(&self, target: &str, message: &str) -> Option<Captured> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .find(|event| {
                event.target == target
                    && event.fields.get("message").map(String::as_str) == Some(message)
            })
            .cloned()
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = HashMap::new();
        event.record(&mut Fields(&mut fields));
        self.events.lock().unwrap().push(Captured {
            target: event.metadata().target().to_string(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

struct Fields<'a>(&'a mut HashMap<String, String>);

impl Visit for Fields<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

/// 编入测试 binary 的应用 section 在每个 App 上都会校验，字段都给缺省值，不影响同一 binary 的其他用例。
#[derive(Deserialize, ConfigSection)]
#[config(namespace = "strict_billing")]
struct BillingConfig {
    #[config(default = "USD")]
    currency: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "strict_plugins.mail")]
struct StrictMailConfig {
    #[allow(dead_code)]
    #[config(default = "localhost")]
    host: String,
}

fn loader(overrides: &[(&str, &str)]) -> ConfigLoader {
    let mut loader = crate::ephemeral::config();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    loader
}

async fn start(overrides: &[(&str, &str)]) -> kxed::Result<Running> {
    App::new().config(loader(overrides)).start().await
}

async fn rejection(overrides: &[(&str, &str)]) -> String {
    match start(overrides).await {
        Ok(_) => panic!("unclaimed configuration must be rejected"),
        Err(error) => {
            let config = error.downcast_ref::<ConfigError>();
            assert!(
                matches!(config, Some(ConfigError::UnclaimedNamespaces { .. })),
                "{error}"
            );
            error.to_string()
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_misspelled_namespace_rejects_startup_by_default() {
    let message = rejection(&[("servr.http.bind", "0.0.0.0:1")]).await;
    assert!(message.contains("servr"), "{message}");
    assert!(message.contains("#[derive(ConfigSection)]"), "{message}");
    assert!(!message.contains("config.strict"), "{message}");

    let message = rejection(&[
        ("strict_plugins.mail.host", "smtp.internal"),
        ("strict_plugins.mial.host", "typo"),
    ])
    .await;
    assert!(message.contains("strict_plugins.mial"), "{message}");
    assert!(!message.contains("strict_plugins.mail"), "{message}");
}

#[tokio::test]
async fn non_strict_mode_starts_and_warns() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    let running = start(&[("servr.http.bind", "0.0.0.0:1"), ("config.strict", "false")])
        .await
        .unwrap();
    running.shutdown().await.unwrap();

    let warning = capture
        .find(
            "kxed::config",
            "config namespace has no schema owner and is ignored",
        )
        .expect("unclaimed namespace warning");
    assert_eq!(warning.level, Level::WARN);
    assert_eq!(
        warning.fields.get("namespace").map(String::as_str),
        Some("servr")
    );
}

/// 认领只看编入 binary 的 section：声明过的 namespace 不必在启动前读取，没有 section 的键即使被读到也拒绝。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_section_compiled_into_the_binary_claims_its_namespace() {
    let running = start(&[("strict_billing.currency", "EUR")]).await.unwrap();
    assert_eq!(running.config::<BillingConfig>().unwrap().currency, "EUR");
    running.shutdown().await.unwrap();

    let error = App::new()
        .config(loader(&[("myapp.name", "orders")]))
        .provide_with(|config| Ok(config.get::<String>("myapp.name")?))
        .start()
        .await
        .err()
        .expect("a key without a section must be rejected");
    assert!(error.to_string().contains("myapp"), "{error}");
}

#[tokio::test]
async fn startup_logs_where_the_configuration_came_from() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    start(&[]).await.unwrap().shutdown().await.unwrap();

    let loaded = capture
        .find("kxed::config", "configuration loaded")
        .expect("configuration loaded event");
    assert_eq!(loaded.level, Level::INFO);
    assert_eq!(
        loaded.fields.get("environment").map(String::as_str),
        Some("test")
    );
    assert_eq!(
        loaded.fields.get("environment_source").map(String::as_str),
        Some("default")
    );
    assert_eq!(
        loaded.fields.get("config_dir").map(String::as_str),
        Some("none")
    );
}
