use super::*;

#[tokio::test]
async fn non_operators_are_denied_and_operators_can_toggle_and_audit() {
    let (mut running, db) = setup().await;
    let page = FeaturesPage::new(running.app().clone());

    assert!(!page.allows(viewer("2", "ops")).await.unwrap());
    assert!(!page.allows(viewer("1", "acme")).await.unwrap());
    assert!(page.allows(viewer("1", "ops")).await.unwrap());

    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let denied = runtime
        .mount("/ops/features", None, viewer("2", "ops"))
        .await;
    assert!(matches!(
        denied,
        Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Forbidden
    ));

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let html = mounted.html.as_str();
    assert!(html.contains("billing-v2"), "{html}");
    assert!(html.contains("dark-mode"), "{html}");
    assert!(html.contains("10%"), "{html}");

    let mut revision = mounted.revision;
    // 全局强制开启 dark-mode
    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(GLOBAL_ENABLE, vec![json!("dark-mode")])],
    )
    .await;
    let features = running.app().features().unwrap();
    assert!(features.is_active("dark-mode", "user:9").await.unwrap());

    // 全局强制关闭
    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(GLOBAL_DISABLE, vec![json!("dark-mode")])],
    )
    .await;
    assert!(!features.is_active("dark-mode", "user:9").await.unwrap());

    // 按范围覆写 tenant:acme 开启
    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("tenant:acme"),
                part: None,
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
                part: None,
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("dark-mode")])],
    )
    .await;
    assert!(
        features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap()
    );
    assert!(
        !features
            .is_active("dark-mode", "tenant:other")
            .await
            .unwrap()
    );

    // 清除范围覆写与全局覆写
    send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![
            call(SCOPE_RESET, vec![json!("dark-mode"), json!("tenant:acme")]),
            call(GLOBAL_RESET, vec![json!("dark-mode")]),
        ],
    )
    .await;
    assert!(
        !features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap()
    );

    // 验证联动 SettingsPlugin::with_audit_log() 写入了带操作者的审计记录
    let logs = audit::records(&db, FEATURES_TABLE).await.unwrap();
    assert_eq!(logs.len(), 5, "{logs:?}");
    assert!(logs.iter().all(|row| row.actor_id.as_deref() == Some("1")));
    assert!(logs.iter().any(|row| row.action == "enable"));
    assert!(logs.iter().any(|row| row.action == "disable"));
    assert!(logs.iter().any(|row| row.action == "reset"));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn hides_nav_entry_when_no_features_declared_by_default_while_direct_visit_still_renders() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_empty")))
        .plugin(SettingsPlugin::new());
    let mut running = harness.boot().await.unwrap();
    let operator = viewer("1", "ops");

    let page = FeaturesPage::new(running.app().clone());
    assert!(!page.allows(operator.clone()).await.unwrap());

    let shown = FeaturesPage::new(running.app().clone()).hide_when_empty(false);
    assert!(shown.allows(operator.clone()).await.unwrap());

    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();
    let mounted = runtime
        .mount("/ops/features", None, operator)
        .await
        .unwrap();
    assert!(!mounted.html.is_empty());

    running.shutdown().await.unwrap();
}

pub(super) fn row_slice<'a>(html: &'a str, feature: &str) -> &'a str {
    let marker = format!("data-feature=\"{feature}\"");
    let start = html
        .find(&marker)
        .unwrap_or_else(|| panic!("missing row for {feature} in {html}"));
    let rest = &html[start..];
    let end = rest[1..]
        .find("data-feature=\"")
        .map_or(rest.len(), |at| at + 1);
    &rest[..end]
}

#[tokio::test]
async fn full_width_table_metadata_button_hierarchy_and_scope_drawer() {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly_ui")))
        .plugin(
            SettingsPlugin::new()
                .with_feature_meta(
                    "billing-v2",
                    FeatureRollout::percent(10),
                    FeatureMeta::new(
                        "Billing Engine V2",
                        "Gradual rollout for the new invoice pipeline.",
                    ),
                )
                .with_feature("dark-mode", FeatureRollout::none())
                .with_feature("legacy-export", FeatureRollout::all()),
        );
    let mut running = harness.boot().await.unwrap();
    let page = FeaturesPage::new(running.app().clone()).with_meta(
        "dark-mode",
        FeatureMeta::new("Dark Theme", "Toggle dark appearance across the console.")
            .with_custom_scope_input(),
    );

    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();

    let operator = viewer("1", "ops");
    let mounted = runtime
        .mount("/ops/features", None, operator.clone())
        .await
        .unwrap();
    let html = mounted.html.as_str();

    // 分类与开关都是分节，由后台画成灰底区块与白面板；不渲染表格，也不产生 .kxed-resource-form 缩窄页面
    assert!(
        html.contains("class=\"kxed-section kxed-features-group\" data-kxed-surface=\"auto\""),
        "{html}"
    );
    assert!(!html.contains("kxed-table"), "{html}");
    assert!(!html.contains("kxed-resource-form"), "{html}");

    // 元数据渲染与无元数据回退
    let billing_row = row_slice(html, "billing-v2");
    assert!(billing_row.contains("Billing Engine V2"), "{billing_row}");
    assert!(
        billing_row.contains("Gradual rollout for the new invoice pipeline."),
        "{billing_row}"
    );
    assert!(billing_row.contains("kxed-features-key"), "{billing_row}");

    let dark_row = row_slice(html, "dark-mode");
    assert!(dark_row.contains("Dark Theme"), "{dark_row}");
    assert!(
        dark_row.contains("Toggle dark appearance across the console."),
        "{dark_row}"
    );

    let legacy_row = row_slice(html, "legacy-export");
    assert!(
        legacy_row.contains("kxed-features-key-primary"),
        "{legacy_row}"
    );
    assert!(!legacy_row.contains("kxed-features-label"), "{legacy_row}");

    // 用开关而非「全局开启/关闭」按钮：默认全量开启时 aria-checked 为 true，其余为 false
    for row in [billing_row, dark_row] {
        assert!(row.contains("role=\"switch\""), "{row}");
        assert!(row.contains("aria-checked=\"false\""), "{row}");
    }
    assert!(legacy_row.contains("role=\"switch\""), "{legacy_row}");
    assert!(legacy_row.contains("aria-checked=\"true\""), "{legacy_row}");
    assert!(!html.contains("Enable globally"), "{html}");
    assert!(!html.contains("Disable globally"), "{html}");

    // 未声明范围配置的纯全局开关不渲染范围覆写按钮，显式配置了范围覆写的 dark-mode 才展示紧凑计数
    assert!(
        !billing_row.contains("kxed-features-scope-toggle"),
        "{billing_row}"
    );
    assert!(
        !legacy_row.contains("kxed-features-scope-toggle"),
        "{legacy_row}"
    );
    assert!(dark_row.contains("Scopes (0)"), "{dark_row}");
    assert!(!html.contains("No scope overrides"), "{html}");
    assert!(!html.contains("kxed-features-scope-panel"), "{html}");

    // 展开 dark-mode 范围覆写管理区
    let mut revision = mounted.revision;
    let expanded_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("dark-mode")])],
    )
    .await;
    assert!(
        expanded_html.contains("kxed-features-scope-panel"),
        "{expanded_html}"
    );
    assert!(
        expanded_html.contains("kxed-features-scope-form"),
        "{expanded_html}"
    );
    assert!(
        !expanded_html.contains("kxed-resource-form"),
        "{expanded_html}"
    );
    assert!(
        row_slice(&expanded_html, "dark-mode").contains("aria-expanded=\"true\""),
        "{expanded_html}"
    );

    // 通过展开表单为 dark-mode 保存一条范围覆写，计数变为 Scopes (1) 且展示覆写项
    let saved_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        vec![
            ComponentUpdate {
                path: "field:scope".to_owned(),
                value: json!("tenant:beta-ops"),
                part: None,
            },
            ComponentUpdate {
                path: "field:active".to_owned(),
                value: json!(true),
                part: None,
            },
        ],
        vec![call(SCOPE_SAVE, vec![json!("dark-mode")])],
    )
    .await;
    assert!(
        row_slice(&saved_html, "dark-mode").contains("Scopes (1)"),
        "{saved_html}"
    );
    assert!(
        saved_html.contains("kxed-features-scope-list"),
        "{saved_html}"
    );
    assert!(saved_html.contains("tenant:beta-ops"), "{saved_html}");

    // 清除覆写后计数回到 Scopes (0)，覆写列表消失
    let reset_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(
            SCOPE_RESET,
            vec![json!("dark-mode"), json!("tenant:beta-ops")],
        )],
    )
    .await;
    assert!(
        row_slice(&reset_html, "dark-mode").contains("Scopes (0)"),
        "{reset_html}"
    );
    assert!(
        !reset_html.contains("kxed-features-scope-list"),
        "{reset_html}"
    );

    // 再次点击折叠范围覆写管理区
    let collapsed_html = send_commit(
        &runtime,
        &mounted,
        &mut revision,
        &operator,
        Vec::new(),
        vec![call(SCOPE_TOGGLE, vec![json!("dark-mode")])],
    )
    .await;
    assert!(
        !collapsed_html.contains("kxed-features-scope-panel"),
        "{collapsed_html}"
    );

    running.shutdown().await.unwrap();
}
