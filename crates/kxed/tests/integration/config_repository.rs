use kxed::plugin::{Plugin, PluginBuild, PluginResult};
use kxed::serde::Deserialize;
use kxed::serde_json::json;
use kxed::{App, ConfigError, ConfigLoader, ConfigSection, RuntimeConfig};

#[derive(Deserialize)]
struct MailConfig {
    host: String,
}

impl ConfigSection for MailConfig {
    const NAMESPACE: &'static str = "plugins.mail";

    fn defaults() -> kxed::serde_json::Value {
        json!({ "host": "compiled.internal" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.host.trim().is_empty() {
            Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "host must not be empty".into(),
            })
        } else {
            Ok(())
        }
    }
}

struct ObservedMailHost(String);
struct MailPlugin;

kxed::config_section!(MailConfig, plugins = [MailPlugin]);

impl Plugin for MailPlugin {
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let config = context.config::<MailConfig>()?;
        context.provide(ObservedMailHost(config.host.clone()))?;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_build_reads_the_frozen_typed_repository() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("plugins.mail.host", "smtp.internal")
        .unwrap()
        .load()
        .unwrap();
    let runtime = RuntimeConfig::from_repository(repository).unwrap();
    let running = App::new()
        .runtime_config(runtime)
        .plugin(MailPlugin)
        .start()
        .await
        .unwrap();
    assert_eq!(
        running.config::<MailConfig>().unwrap().host,
        "smtp.internal"
    );
    assert_eq!(
        running.state::<ObservedMailHost>().unwrap().0,
        "smtp.internal"
    );
    running.shutdown().await.unwrap();
}

#[test]
fn a_coerced_server_section_still_fails_closed_on_an_unknown_key() {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", 1)
        .unwrap()
        .with_override("server.http.bindd", "0.0.0.0:8080")
        .unwrap()
        .load()
        .unwrap();
    let error = match RuntimeConfig::from_repository(repository) {
        Ok(_) => panic!("unknown server key must fail closed"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("bindd"), "{error}");
}

#[test]
fn an_invalid_audit_actor_id_type_fails_closed_before_boot() {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("audit.actor_id_type", "serial")
        .unwrap()
        .load()
        .unwrap();
    let error = match RuntimeConfig::from_repository(repository) {
        Ok(_) => panic!("unknown actor id type must fail closed"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("audit.actor_id_type"), "{error}");
}
