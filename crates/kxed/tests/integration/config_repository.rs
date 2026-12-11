use kxed::app::AppCtxAccess as _;
use kxed::config::{ConfigLoader, ConfigSection};
use kxed::plugin::{Plugin, PluginBuild, PluginResult};
use kxed::serde::Deserialize;
use kxed::App;

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "plugins.mail", owners = [MailPlugin], check = check_mail)]
struct MailConfig {
    #[config(default = "compiled.internal")]
    host: String,
}

fn check_mail(config: &MailConfig) -> Result<(), String> {
    if config.host.trim().is_empty() {
        Err("host must not be empty".to_owned())
    } else {
        Ok(())
    }
}

struct ObservedMailHost(String);
struct MailPlugin;

impl Plugin for MailPlugin {
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let config = context.config::<MailConfig>()?;
        context.provide(ObservedMailHost(config.host.clone()))?;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_build_reads_the_frozen_typed_repository() {
    let loader = crate::ephemeral::config()
        .with_override("plugins.mail.host", "smtp.internal")
        .unwrap();
    let running = App::new()
        .config(loader)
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

fn check_error(loader: ConfigLoader) -> String {
    let report = App::new().config(loader).check_config();
    assert!(!report.is_ok(), "{report}");
    report.errors.join("\n")
}

#[test]
fn a_coerced_server_section_still_fails_closed_on_an_unknown_key() {
    let loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", "true")
        .unwrap()
        .with_override("server.http.bindd", "0.0.0.0:8080")
        .unwrap();
    let error = check_error(loader);
    assert!(error.contains("bindd"), "{error}");
}

#[test]
fn an_invalid_audit_actor_id_type_fails_closed_before_boot() {
    let loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("audit.actor_id_type", "serial")
        .unwrap();
    let error = check_error(loader);
    assert!(error.contains("audit.actor_id_type"), "{error}");
}
