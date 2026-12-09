use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugins::cache::CachePlugin;
use kxed_plugins::session::lease::DeviceLeasePlugin;

pub async fn running() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .boot()
        .await
        .expect("the cache and device lease plugins boot")
}
