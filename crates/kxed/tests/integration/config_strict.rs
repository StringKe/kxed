use kxed::serde::Deserialize;
use kxed::{App, ConfigError, ConfigLoader, ConfigSection, Running, RuntimeConfig};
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

#[derive(Deserialize)]
struct BillingConfig {
    #[allow(dead_code)]
    currency: String,
}

impl ConfigSection for BillingConfig {
    const NAMESPACE: &'static str = "billing";
}

fn loader(overrides: &[(&str, &str)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for (key, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ]
    .iter()
    .chain(overrides)
    {
        loader = loader.with_override(key, *value).unwrap();
    }
    loader
}

async fn start(runtime: RuntimeConfig) -> kxed::Result<Running> {
    App::new().runtime_config(runtime).start().await
}

fn runtime(overrides: &[(&str, &str)]) -> RuntimeConfig {
    RuntimeConfig::from_repository(loader(overrides).load().unwrap()).unwrap()
}

async fn rejection(runtime: RuntimeConfig) -> String {
    match start(runtime).await {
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
    let message = rejection(runtime(&[("servr.http.bind", "0.0.0.0:1")])).await;
    assert!(message.contains("servr"), "{message}");
    assert!(message.contains("kxed::config_section!"), "{message}");
    assert!(!message.contains("config.strict"), "{message}");

    let runtime = runtime(&[
        ("plugins.mail.host", "smtp.internal"),
        ("plugins.mial.host", "typo"),
    ]);
    runtime.repository().section::<MailConfig>().unwrap();
    let message = rejection(runtime).await;
    assert!(message.contains("plugins.mial"), "{message}");
    assert!(!message.contains("plugins.mail"), "{message}");
}

#[derive(Deserialize)]
struct MailConfig {
    #[allow(dead_code)]
    host: String,
}

impl ConfigSection for MailConfig {
    const NAMESPACE: &'static str = "plugins.mail";
}

#[tokio::test]
async fn non_strict_mode_starts_and_warns() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    let running = start(runtime(&[
        ("servr.http.bind", "0.0.0.0:1"),
        ("config.strict", "false"),
    ]))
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn business_configuration_read_before_start_is_claimed() {
    let runtime = runtime(&[("billing.currency", "EUR")]);
    runtime.repository().section::<BillingConfig>().unwrap();
    start(runtime).await.unwrap().shutdown().await.unwrap();

    let runtime = runtime_with_raw_read(&[("myapp.name", "orders")]);
    start(runtime).await.unwrap().shutdown().await.unwrap();

    let runtime = runtime_with_raw_read(&[("myapp.name", "orders"), ("myapp.nmae", "typo")]);
    let message = match start(runtime).await {
        Ok(_) => panic!("a misspelled sibling key must be rejected"),
        Err(error) => error.to_string(),
    };
    assert!(message.contains("myapp.nmae"), "{message}");
}

fn runtime_with_raw_read(overrides: &[(&str, &str)]) -> RuntimeConfig {
    let runtime = runtime(overrides);
    assert_eq!(
        runtime.repository().get::<String>("myapp.name").unwrap(),
        "orders"
    );
    runtime
}

#[tokio::test]
async fn startup_logs_where_the_configuration_came_from() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    start(runtime(&[])).await.unwrap().shutdown().await.unwrap();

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
