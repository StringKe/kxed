//! 生命周期与配置：`ProcedurePlugin` 的启动校验、路由表与配置 section 的缺省值。

use kxed_core::ConfigSection;
use kxed_core::http::{Method, Router};
use kxed_core::plugin::Plugin;
use kxed_core::testing::PluginHarness;
use kxed_runtime::procedure::{ProcedurePlugin, RpcConfig};

#[tokio::test]
async fn routes_list_the_two_endpoints_the_plugin_mounts() {
    let mut running = PluginHarness::new()
        .config_override("rpc.min_api_version", 1)
        .plugin(ProcedurePlugin::new().with_api_version(1))
        .boot()
        .await
        .unwrap();
    let config = running
        .config_repository()
        .expect("the harness installs the configuration");
    let routes = ProcedurePlugin::new()
        .with_api_version(1)
        .routes(&config)
        .unwrap();
    let listed: Vec<(String, Method)> = routes
        .iter()
        .flat_map(|route| {
            route
                .methods
                .iter()
                .map(|method| (route.path.clone(), method.clone()))
        })
        .collect();
    assert!(listed.contains(&("/_rpc/{name}".to_owned(), Method::POST)));
    assert!(listed.contains(&("/_rpc/_describe".to_owned(), Method::GET)));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn generation_zero_refuses_to_start_and_the_default_is_one() {
    assert_eq!(ProcedurePlugin::new().version(), 1);
    let outcome = PluginHarness::new()
        .plugin(ProcedurePlugin::new().with_api_version(0))
        .boot_http(Router::new(), None)
        .await;
    let error = match outcome {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("expected the boot to fail")
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("api_version must be at least 1"), "{error}");
}

#[test]
fn the_configuration_section_defaults_to_a_local_only_process() {
    assert_eq!(RpcConfig::default().min_api_version, 1);
    assert_eq!(
        <RpcConfig as ConfigSection>::defaults(),
        serde_json::json!({ "min_api_version": 1, "local": [] })
    );
}
