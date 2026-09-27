use kxed::plugin::{Plugin, PluginBuild, PluginRegistry, PluginResult};
use kxed::{App, RuntimeConfig};

struct Marker(&'static str);

struct MarkerPlugin;

impl Plugin for MarkerPlugin {
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        context.provide(Marker("composed"))?;
        Ok(())
    }
}

#[tokio::test]
async fn app_accepts_a_plugin_collection_without_changing_the_default_assembly() {
    let mut plugins = PluginRegistry::new();
    plugins.try_register(MarkerPlugin).unwrap();

    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .plugins(plugins)
        .start()
        .await
        .unwrap();

    assert_eq!(running.state::<Marker>().unwrap().0, "composed");
    running.shutdown().await.unwrap();
}
