use kxed_plugins::settings::FeatureRollout;

include!("../../common/settings_config.rs");

/// 名字不合规、重复声明与超过 100 的百分比：预检与启动同一条配置错误。
#[tokio::test]
async fn the_config_check_and_start_reject_the_same_declarations() {
    let declarations = [
        (
            SettingsPlugin::new().with_feature("Billing V2", FeatureRollout::all()),
            "not a valid feature name",
        ),
        (
            SettingsPlugin::new()
                .with_feature("beta", FeatureRollout::all())
                .with_feature("beta", FeatureRollout::none()),
            "declared twice",
        ),
        (
            SettingsPlugin::new().with_feature("beta", FeatureRollout::percent(101)),
            "more than 100 percent",
        ),
    ];
    for (plugin, expected) in declarations {
        let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
        let checked = plugin.check_config(&probe).expect_err(expected);
        assert!(checked.to_string().contains(expected), "{checked}");
        assert!(checked.is_configuration(), "{checked}");

        let db = sqlite();
        let harness = PluginHarness::new()
            .config_override("database.url", db.url.as_str())
            .plugin(seaorm())
            .plugin(plugin);
        let error = start_error(harness).await;
        assert!(error.to_string().contains(expected), "{error}");
        assert!(error.is_configuration(), "{error}");
    }
}
