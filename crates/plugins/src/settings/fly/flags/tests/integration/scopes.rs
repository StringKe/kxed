use super::controls::row_slice;
use super::*;

#[tokio::test]
async fn pure_global_flag_hides_scope_controls_even_with_legacy_overrides() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Migrator>(MigrationLock::new("test_features_fly_global_only")),
        )
        .plugin(SettingsPlugin::new().with_feature_meta(
            "maintenance-banner",
            FeatureRollout::none(),
            FeatureMeta::new("Maintenance Banner", "Show a site-wide maintenance notice."),
        ));
    let mut running = harness.boot().await.unwrap();
    let features = running.app().features().unwrap();
    // 模拟库里残留的历史 scope override
    features
        .enable("maintenance-banner", Some("tenant:legacy"))
        .await
        .unwrap();

    let page = FeaturesPage::new(running.app().clone());
    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let html = mounted.html.__rendered();

    assert!(html.contains("Maintenance Banner"), "{html}");
    assert!(!html.contains("kxed-features-scope-toggle"), "{html}");
    assert!(!html.contains("kxed-features-actions-divider"), "{html}");
    assert!(!html.contains("Scopes ("), "{html}");
    assert!(!html.contains("kxed-table-expanded-row"), "{html}");
    assert!(!html.contains("tenant:legacy"), "{html}");
    assert!(!html.contains("Actions &amp; scopes"), "{html}");

    // 即使伪造 SCOPE_TOGGLE 或 SCOPE_SAVE 事件，纯全局开关也不展开且不写入覆写
    let mut revision = mounted.revision;
    let after_toggle = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("maintenance-banner")])],
    )
    .await;
    assert!(
        !after_toggle.contains("kxed-table-expanded-row"),
        "{after_toggle}"
    );

    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("tenant:injected"),
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("maintenance-banner")])],
    )
    .await;
    assert!(!features
        .is_active("maintenance-banner", "tenant:injected")
        .await
        .unwrap());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn static_scope_options_render_searchable_select_and_prefer_option_labels() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Migrator>(MigrationLock::new("test_features_fly_static_options")),
        )
        .plugin(
            SettingsPlugin::new()
                .with_feature_meta(
                    "billing-v2",
                    FeatureRollout::none(),
                    FeatureMeta::new("Billing V2", "Enable new billing engine per tenant.")
                        .with_scope_options([
                            ScopeOption::new("tenant:acme", "Acme Corp"),
                            ScopeOption::new("tenant:beta", "Beta Labs"),
                        ]),
                )
                .with_feature("global-switch", FeatureRollout::none()),
        );
    let mut running = harness.boot().await.unwrap();
    let features = running.app().features().unwrap();
    // 预先写入一条不在当前选项列表里的历史覆写，验证回退展示原始 scope_key
    features
        .enable("billing-v2", Some("tenant:legacy-raw"))
        .await
        .unwrap();

    let page = FeaturesPage::new(running.app().clone());
    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let html = mounted.html.__rendered();

    assert!(
        row_slice(html, "billing-v2").contains("Scopes (1)"),
        "{html}"
    );
    assert!(
        !row_slice(html, "global-switch").contains("kxed-features-scope-toggle"),
        "{html}"
    );

    let mut revision = mounted.revision;
    let expanded_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("billing-v2")])],
    )
    .await;
    // 表单为 searchable Select（role="combobox" + x-model="search"），非裸 TextInput
    assert!(
        expanded_html.contains("role=\"combobox\""),
        "{expanded_html}"
    );
    assert!(
        expanded_html.contains("x-model=\"search\""),
        "{expanded_html}"
    );
    assert!(!expanded_html.contains("type=\"text\""), "{expanded_html}");
    assert!(expanded_html.contains("Acme Corp"), "{expanded_html}");
    assert!(expanded_html.contains("Beta Labs"), "{expanded_html}");
    assert!(
        expanded_html.contains("tenant:legacy-raw"),
        "{expanded_html}"
    );

    // 拒绝不在静态选项中的非法范围提交
    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("tenant:not-in-list"),
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("billing-v2")])],
    )
    .await;
    assert!(!features
        .is_active("billing-v2", "tenant:not-in-list")
        .await
        .unwrap());

    // 选择有效选项保存后，已保存覆写列表优先展示 label（Acme Corp）并附带原始 scope_key
    let saved_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("tenant:acme"),
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("billing-v2")])],
    )
    .await;
    assert!(features
        .is_active("billing-v2", "tenant:acme")
        .await
        .unwrap());
    assert!(
        row_slice(&saved_html, "billing-v2").contains("Scopes (2)"),
        "{saved_html}"
    );
    assert!(
        saved_html.contains("kxed-features-scope-label\">Acme Corp</span>"),
        "{saved_html}"
    );
    assert!(saved_html.contains("tenant:acme"), "{saved_html}");
    assert!(saved_html.contains("tenant:legacy-raw"), "{saved_html}");

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn async_scope_loader_fetches_options_renders_select_and_handles_errors() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Migrator>(MigrationLock::new("test_features_fly_async_loader")),
        )
        .plugin(
            SettingsPlugin::new()
                .with_feature("regional-rollout", FeatureRollout::none())
                .with_feature("flaky-loader", FeatureRollout::none()),
        );
    let mut running = harness.boot().await.unwrap();
    let page = FeaturesPage::new(running.app().clone())
        .with_meta(
            "regional-rollout",
            FeatureMeta::label("Regional Rollout").with_scope_loader(|| async {
                Ok::<_, &'static str>(vec![
                    ScopeOption::new("region:us-east", "US East"),
                    ScopeOption::new("region:eu-west", "EU West"),
                ])
            }),
        )
        .with_meta(
            "flaky-loader",
            FeatureMeta::label("Flaky Loader")
                .with_scope_loader(|| async { Err::<Vec<ScopeOption>, _>("upstream timeout") }),
        );

    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let mut revision = mounted.revision;

    // 展开异步加载开关：拉取选项并以可搜索 Select 渲染
    let expanded_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("regional-rollout")])],
    )
    .await;
    assert!(
        expanded_html.contains("role=\"combobox\""),
        "{expanded_html}"
    );
    assert!(
        expanded_html.contains("x-model=\"search\""),
        "{expanded_html}"
    );
    assert!(expanded_html.contains("US East"), "{expanded_html}");
    assert!(expanded_html.contains("EU West"), "{expanded_html}");

    // 保存覆写并验证已保存列表展示异步拉取的 label
    let saved_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("region:eu-west"),
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("regional-rollout")])],
    )
    .await;
    let features = running.app().features().unwrap();
    assert!(features
        .is_active("regional-rollout", "region:eu-west")
        .await
        .unwrap());
    assert!(
        saved_html.contains("kxed-features-scope-label\">EU West</span>"),
        "{saved_html}"
    );
    assert!(saved_html.contains("region:eu-west"), "{saved_html}");

    // 异步加载失败时不崩溃，展示告警提示
    let failed_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("flaky-loader")])],
    )
    .await;
    assert!(
        failed_html.contains("Could not load scope options right now"),
        "{failed_html}"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_custom_scope_input_renders_text_input_and_accepts_manual_scope() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Migrator>(MigrationLock::new("test_features_fly_custom_input")),
        )
        .plugin(SettingsPlugin::new().with_feature_meta(
            "debug-trace",
            FeatureRollout::none(),
            FeatureMeta::label("Debug Trace").with_custom_scope_input(),
        ));
    let mut running = harness.boot().await.unwrap();
    let page = FeaturesPage::new(running.app().clone());
    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let mut revision = mounted.revision;

    let expanded_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("debug-trace")])],
    )
    .await;
    assert!(expanded_html.contains("type=\"text\""), "{expanded_html}");
    assert!(
        !expanded_html.contains("role=\"combobox\""),
        "{expanded_html}"
    );

    let saved_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("user:42"),
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("debug-trace")])],
    )
    .await;
    let features = running.app().features().unwrap();
    assert!(features.is_active("debug-trace", "user:42").await.unwrap());
    assert!(saved_html.contains("user:42"), "{saved_html}");

    running.shutdown().await.unwrap();
}
