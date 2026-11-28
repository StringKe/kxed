//! `rpc.*` 的校验：四个拒绝分支在 `config check` 预检与启动时给出同一结论、同一类别。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_runtime::procedure::ProcedurePlugin;
use serde_json::{json, Value};

fn cases() -> [(&'static str, Vec<(&'static str, Value)>); 4] {
    [
        (
            "rpc.min_api_version must be at least 1",
            vec![("rpc.min_api_version", json!(0))],
        ),
        (
            "rpc.remote must be an http:// or https:// address",
            vec![("rpc.remote", json!("ftp://example.test"))],
        ),
        (
            "rpc.local only applies together with rpc.remote",
            vec![("rpc.local", json!(["fs."]))],
        ),
        (
            "rpc.local prefixes must not be empty",
            vec![
                ("rpc.remote", json!("http://127.0.0.1:1")),
                ("rpc.local", json!([""])),
            ],
        ),
    ]
}

#[tokio::test]
async fn the_config_check_and_start_reject_the_same_rpc_configuration() {
    for (expected, overrides) in cases() {
        let mut loader = ConfigLoader::testing();
        for (key, value) in &overrides {
            loader = loader.with_override(key, value.clone()).unwrap();
        }
        let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
        for checked in [
            ProcedurePlugin::check_type_config(&probe),
            ProcedurePlugin::new().check_config(&probe),
        ] {
            let error = checked.expect_err(expected);
            assert!(error.to_string().contains(expected), "{expected}: {error}");
            assert!(error.is_configuration(), "{expected}: {error}");
        }

        let mut harness = PluginHarness::new().plugin(ProcedurePlugin::new());
        for (key, value) in overrides {
            harness = harness.config_override(key, value);
        }
        let error = match harness.boot().await {
            Ok(mut running) => {
                running.shutdown().await.unwrap();
                panic!("{expected}: the start must fail closed");
            }
            Err(error) => error,
        };
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        assert!(error.is_configuration(), "{expected}: {error}");
    }
}
