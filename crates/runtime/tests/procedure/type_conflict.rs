//! 两个对外 procedure 用了同名但结构不同的类型：`config check` 预检与启动都失败，错误点名两个 procedure。
//! 单独成一个测试 binary，冲突的 procedure 不能进 `integration` 那组。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, ConfigLoader};
use kxed_runtime::procedure::{query, ProcedurePlugin};

mod billing {
    #[derive(Debug, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
    pub struct Item {
        pub sku: String,
    }
}

mod shipping {
    #[derive(Debug, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
    pub struct Item {
        pub weight: u32,
    }
}

#[query(name = "billing.item")]
async fn billing_item(_ctx: &AppCtx) -> Result<billing::Item, AppErr> {
    Ok(billing::Item {
        sku: "A".to_owned(),
    })
}

#[query(name = "shipping.item")]
async fn shipping_item(_ctx: &AppCtx) -> Result<shipping::Item, AppErr> {
    Ok(shipping::Item { weight: 1 })
}

const EXPECTED: [&str; 3] = [
    "type `Item` has two different definitions",
    "`billing.item`",
    "`shipping.item`",
];

#[test]
fn the_config_check_rejects_a_type_name_with_two_definitions() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let error = ProcedurePlugin::new()
        .check_config(&probe)
        .expect_err("two definitions of Item");
    assert!(error.is_configuration(), "{error}");
    for part in EXPECTED {
        assert!(error.to_string().contains(part), "{part}: {error}");
    }
    assert!(error.to_string().contains("#[schema(as = ..)]"), "{error}");
}

#[tokio::test]
async fn the_start_fails_with_the_same_conclusion() {
    let error = match PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot()
        .await
    {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("the start must fail on the conflicting type");
        }
        Err(error) => error,
    };
    assert!(error.is_configuration(), "{error}");
    for part in EXPECTED {
        assert!(error.to_string().contains(part), "{part}: {error}");
    }
}
