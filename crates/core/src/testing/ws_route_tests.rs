use super::PluginHarness;
use crate::plugin::{Plugin, PluginBuild, PluginResult};
use crate::WsRoutes;

struct WsRoutePlugin;

impl Plugin for WsRoutePlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.state::<WsRoutes>()?
            .ws("/_probe", |_socket| async { Ok(()) })?;
        Ok(())
    }
}

#[tokio::test]
async fn harness_boots_a_plugin_that_registers_websocket_routes() {
    let mut running = PluginHarness::new()
        .plugin(WsRoutePlugin)
        .boot()
        .await
        .unwrap();

    assert_eq!(running.ws_route_paths(), vec!["/_probe"]);
    assert!(running.ws_routes()[0].get.is_none());

    let registry = running.require_state::<WsRoutes>().unwrap();
    assert!(registry.ws("/_late", |_socket| async { Ok(()) }).is_err());

    running.shutdown().await.unwrap();
}
