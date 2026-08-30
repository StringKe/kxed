#![cfg(feature = "testing")]

use kxed::plugin::{Plugin, PluginBuild, PluginResult};
use kxed::testing::PluginHarness;

struct FacadeProbe;

impl Plugin for FacadeProbe {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(47_usize)?;
        Ok(())
    }
}

#[tokio::test]
async fn facade_exposes_the_plugin_harness() {
    let mut running = PluginHarness::new()
        .plugin(FacadeProbe)
        .boot()
        .await
        .unwrap();
    assert_eq!(*running.require_state::<usize>().unwrap(), 47);
    running.shutdown().await.unwrap();
}
