use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugin_cache::CachePlugin;
use kxed_plugin_device_lease::DeviceLeasePlugin;

pub async fn running() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .boot()
        .await
        .expect("the cache and device lease plugins boot")
}
