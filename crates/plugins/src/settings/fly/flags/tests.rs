use super::render::{messages, SOURCES};

#[test]
fn all_locales_parse_and_share_english_keys() {
    let _ = messages();
    let en = SOURCES.iter().find(|(lang, _)| *lang == "en").unwrap().1;
    let keys: Vec<&str> = en
        .lines()
        .filter_map(|line| line.split_once(" = ").map(|(k, _)| k.trim()))
        .filter(|key| !key.is_empty())
        .collect();
    for (lang, content) in SOURCES {
        for key in &keys {
            assert!(
                content.contains(&format!("{key} =")),
                "locale {lang} missing key {key}"
            );
        }
    }
}

#[test]
fn features_css_includes_mobile_card_stacking_under_40rem() {
    let css = include_str!("features.css");
    let block = css
        .split("@media (max-width: 40rem)")
        .nth(1)
        .expect("features.css should define @media (max-width: 40rem)");
    assert!(
        block.contains(".kxed-features-table > .kxed-table-head"),
        "{block}"
    );
    assert!(block.contains("display: none"), "{block}");
    assert!(
        block.contains(".kxed-features-table .kxed-table-row"),
        "{block}"
    );
    assert!(
        block.contains("grid-template-columns: minmax(0, 1fr)"),
        "{block}"
    );
    assert!(block.contains("overflow-wrap: anywhere"), "{block}");
}

#[cfg(feature = "seaorm-sqlite")]
mod integration {
    use super::super::{
        FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_RESET, SCOPE_SAVE,
        SCOPE_TOGGLE,
    };
    use crate::settings::{
        AppCtxFeatures, FeatureMeta, FeatureRollout, ScopeOption, SettingsPlugin, FEATURES_TABLE,
    };
    use crate::seaorm::sea_orm::DatabaseConnection;
    use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
    use crate::seaorm::{audit, MigrationLock, SeaOrmPlugin};
    use kxed_core::auth::{
        Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
        FilterRequest, PrincipalUid,
    };
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::fly::sdui::{LiveErrorKind, LivecellRuntime, MountError, Viewer};
    use std::sync::Arc;
    use kxed_livecell::{
        ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Effect, MountedPage,
        PROTOCOL_VERSION,
    };
    use serde_json::{json, Value};

    struct Migrator;

    #[crate::seaorm::sea_orm_migration::async_trait::async_trait]
    impl MigratorTrait for Migrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut list = audit::history_migrations();
            list.extend(SettingsPlugin::migrations());
            list
        }
    }

    async fn setup() -> (kxed_core::testing::RunningPluginHarness, DatabaseConnection) {
        let harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("database.max_connections", 1)
            .plugin(
                SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly")),
            )
            .plugin(
                SettingsPlugin::new()
                    .with_feature("billing-v2", FeatureRollout::percent(10))
                    .with_feature_meta(
                        "dark-mode",
                        FeatureRollout::none(),
                        FeatureMeta::default().with_custom_scope_input(),
                    )
                    .with_audit_log(),
            );
        let running = harness.boot().await.unwrap();
        let db = (*running.app().state::<DatabaseConnection>().unwrap()).clone();
        (running, db)
    }

    struct OpsAuthorizer;

    impl Authorizer for OpsAuthorizer {
        fn inspect<'a>(
            &'a self,
            request: &'a AuthzRequest,
        ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
            let allowed = request.principal.id() == "1"
                && request.context.tenant.as_deref() == Some("ops");
            Box::pin(async move {
                Ok(if allowed {
                    AuthzDecision::allow(vec!["ops-features".to_owned()], 0)
                } else {
                    AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
                })
            })
        }

        fn plan_filter<'a>(
            &'a self,
            _request: &'a FilterRequest,
        ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
            Box::pin(async move { Ok(FilterPlan::AllowAll) })
        }
    }

    fn viewer(subject: &str, tenant: &str) -> Viewer {
        let authorizer: Arc<dyn Authorizer> = Arc::new(OpsAuthorizer);
        Viewer::authenticated(subject)
            .with_guard("web")
            .with_tenant(tenant)
            .with_principal(PrincipalUid::new("user", subject).unwrap())
            .with_authorizer(authorizer)
    }

    async fn send_commit(
        runtime: &LivecellRuntime,
        mounted: &MountedPage,
        revision: &mut u64,
        viewer: &Viewer,
        updates: Vec<ComponentUpdate>,
        calls: Vec<ComponentCall>,
    ) -> String {
        let target = calls
            .first()
            .map(|call| call.method.clone())
            .unwrap_or_default();
        let message = ClientMessage {
            version: PROTOCOL_VERSION,
            connection: mounted.connection.clone(),
            page: mounted.page.clone(),
            guard: mounted.guard.clone(),
            csrf: mounted.csrf.clone(),
            revision: *revision,
            event_id: format!("ev-{}", *revision),
            kind: ClientKind::Event,
            target,
            payload: Value::Object(serde_json::Map::new()),
            updates,
            calls,
        };
        let response = runtime.handle(message, viewer).await.unwrap();
        *revision = response.revision;
        response
            .effects
            .into_iter()
            .find_map(|effect| match effect {
                Effect::Morph { html, .. } => Some(html),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn call(method: &str, params: Vec<Value>) -> ComponentCall {
        ComponentCall {
            method: method.to_owned(),
            params,
            metadata: Value::Null,
        }
    }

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
        let html = mounted.html.__rendered();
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
                },
                ComponentUpdate {
                    path: "field:active".to_owned(),
                    value: json!(true),
                },
            ],
            vec![call(SCOPE_SAVE, vec![json!("dark-mode")])],
        )
        .await;
        assert!(features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap());
        assert!(!features
            .is_active("dark-mode", "tenant:other")
            .await
            .unwrap());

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
        assert!(!features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap());

        // 验证联动 SettingsPlugin::with_audit_log() 写入了带操作者的审计记录
        let logs = audit::records(&db, FEATURES_TABLE).await.unwrap();
        assert_eq!(logs.len(), 5, "{logs:?}");
        assert!(logs.iter().all(|row| row.actor_id.as_deref() == Some("1")));
        assert!(logs.iter().any(|row| row.action == "enable"));
        assert!(logs.iter().any(|row| row.action == "disable"));
        assert!(logs.iter().any(|row| row.action == "reset"));

        running.shutdown().await.unwrap();
    }

    fn row_slice<'a>(html: &'a str, feature: &str) -> &'a str {
        let marker = format!("data-feature=\"{feature}\"");
        let start = html
            .find(&marker)
            .unwrap_or_else(|| panic!("missing row for {feature} in {html}"));
        let rest = &html[start..];
        let end = rest.find("</tr>").unwrap_or(rest.len());
        &rest[..end]
    }

    #[tokio::test]
    async fn full_width_table_metadata_button_hierarchy_and_scope_drawer() {
        let harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("database.max_connections", 1)
            .plugin(
                SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly_ui")),
            )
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
        let html = mounted.html.__rendered();

        // 1. 全宽紧凑表格结构：不产生 .kxed-resource-form 缩窄页面，也不再按开关堆叠 .kxed-section 卡片
        assert!(html.contains("kxed-table-wrap"), "{html}");
        assert!(html.contains("kxed-table-scroll"), "{html}");
        assert!(html.contains("kxed-features-table"), "{html}");
        assert!(!html.contains("kxed-resource-form"), "{html}");
        assert!(!html.contains("kxed-section"), "{html}");

        // 2. 元数据渲染与无元数据回退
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

        // 3. 生效态按钮主次：克制 outlined/ghost，禁止无间距红绿实心按钮硬贴
        assert!(
            billing_row.contains("kxed-features-actions"),
            "{billing_row}"
        );
        assert!(
            billing_row.contains("kxed-color-success kxed-button-outlined"),
            "{billing_row}"
        );
        assert!(
            billing_row.contains("kxed-color-danger kxed-button-outlined"),
            "{billing_row}"
        );
        assert!(!billing_row.contains("disabled"), "{billing_row}");

        // 默认全量关闭：开启可用 outlined，关闭为 disabled
        assert!(
            dark_row.contains("kxed-color-success kxed-button-outlined"),
            "{dark_row}"
        );
        assert!(
            !dark_row.contains("kxed-color-danger kxed-button-outlined"),
            "{dark_row}"
        );
        assert!(dark_row.contains("disabled"), "{dark_row}");

        // 默认全量开启：关闭可用 outlined，开启为 disabled
        assert!(
            !legacy_row.contains("kxed-color-success kxed-button-outlined"),
            "{legacy_row}"
        );
        assert!(
            legacy_row.contains("kxed-color-danger kxed-button-outlined"),
            "{legacy_row}"
        );
        assert!(legacy_row.contains("disabled"), "{legacy_row}");

        // 4. 未声明范围配置的纯全局开关不渲染范围覆写按钮，显式配置了范围覆写的 dark-mode 才展示紧凑计数
        assert!(!billing_row.contains("kxed-features-scope-toggle"), "{billing_row}");
        assert!(!legacy_row.contains("kxed-features-scope-toggle"), "{legacy_row}");
        assert!(dark_row.contains("Scopes (0)"), "{dark_row}");
        assert!(!html.contains("No scope overrides"), "{html}");
        assert!(!html.contains("kxed-table-expanded-row"), "{html}");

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
            expanded_html.contains("kxed-table-expanded-row"),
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
                },
                ComponentUpdate {
                    path: "field:active".to_owned(),
                    value: json!(true),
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
            !collapsed_html.contains("kxed-table-expanded-row"),
            "{collapsed_html}"
        );

        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn pure_global_flag_hides_scope_controls_even_with_legacy_overrides() {
        let harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("database.max_connections", 1)
            .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(
                "test_features_fly_global_only",
            )))
            .plugin(
                SettingsPlugin::new().with_feature_meta(
                    "maintenance-banner",
                    FeatureRollout::none(),
                    FeatureMeta::new("Maintenance Banner", "Show a site-wide maintenance notice."),
                ),
            );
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
        assert!(!after_toggle.contains("kxed-table-expanded-row"), "{after_toggle}");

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
            .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(
                "test_features_fly_static_options",
            )))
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

        assert!(row_slice(html, "billing-v2").contains("Scopes (1)"), "{html}");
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
        assert!(expanded_html.contains("role=\"combobox\""), "{expanded_html}");
        assert!(expanded_html.contains("x-model=\"search\""), "{expanded_html}");
        assert!(!expanded_html.contains("type=\"text\""), "{expanded_html}");
        assert!(expanded_html.contains("Acme Corp"), "{expanded_html}");
        assert!(expanded_html.contains("Beta Labs"), "{expanded_html}");
        assert!(expanded_html.contains("tenant:legacy-raw"), "{expanded_html}");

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
            .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(
                "test_features_fly_async_loader",
            )))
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
                FeatureMeta::label("Flaky Loader").with_scope_loader(|| async {
                    Err::<Vec<ScopeOption>, _>("upstream timeout")
                }),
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
        assert!(expanded_html.contains("role=\"combobox\""), "{expanded_html}");
        assert!(expanded_html.contains("x-model=\"search\""), "{expanded_html}");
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
            .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(
                "test_features_fly_custom_input",
            )))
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
        assert!(!expanded_html.contains("role=\"combobox\""), "{expanded_html}");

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
        assert!(features
            .is_active("debug-trace", "user:42")
            .await
            .unwrap());
        assert!(saved_html.contains("user:42"), "{saved_html}");

        running.shutdown().await.unwrap();
    }
}
