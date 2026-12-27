use super::*;

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 160,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn select_and_select_filter_never_emit_duplicate_option_values(
        static_opts in prop::collection::vec(option_pair_strategy(), 0..8),
        async_opts in prop::collection::vec(option_pair_strategy(), 0..8),
    ) {
        let mut expected_order = Vec::new();
        let mut seen = HashSet::new();
        for (value, _) in static_opts.iter().chain(async_opts.iter()) {
            if seen.insert(value.clone()) {
                expected_order.push(value.clone());
            }
        }
        let async_json: Vec<_> = async_opts
            .iter()
            .map(|(v, l)| json!({ "value": v, "label": l }))
            .collect();
        let state = json!({
            "$async_options": { "tenant": async_json },
            "$async_filter_options": { "status": async_json },
        });
        let (select_html, filter_html) = build_rt().block_on(async {
            let runtime = LivecellRuntime::default();
            let (s1, st1) = (static_opts.clone(), state.clone());
            runtime
                .page("/select", move || SelectPage {
                    static_opts: s1.clone(),
                    async_state: st1.clone(),
                })
                .expect("register select");
            let (s2, st2) = (static_opts.clone(), state.clone());
            runtime
                .page("/items", move || SelectFilterPage {
                    table: TableState::new("items", MemoryRecords::new([])),
                    static_opts: s2.clone(),
                    async_state: st2.clone(),
                })
                .expect("register filter");
            let p1 = runtime.test("/select", Viewer::anonymous()).await.unwrap();
            let p2 = runtime.test("/items", Viewer::anonymous()).await.unwrap();
            (p1.html().to_owned(), p2.html().to_owned())
        });
        // 缺省筛选栏把控件渲染两份（主行即时、窄屏抽屉草稿），各自查重。
        let (row, drawer) = filter_html
            .split_once("kxed-bar-filter-backdrop")
            .expect("narrow drawer");
        for values in [
            extract_non_empty_values(&select_html),
            extract_non_empty_values(row),
            extract_non_empty_values(drawer),
        ] {
            let unique: HashSet<&String> = values.iter().collect();
            prop_assert_eq!(unique.len(), values.len());
            prop_assert_eq!(values, expected_order.clone());
        }
    }

    #[test]
    fn panel_custom_filter_with_matching_text_input_renders_label_once(
        label in unicode_label_strategy(),
    ) {
        let html = build_rt().block_on(async {
            let runtime = LivecellRuntime::default();
            let label_clone = label.clone();
            runtime
                .page("/audit", move || CustomFilterPage {
                    table: TableState::new("audit_logs", MemoryRecords::new([])),
                    label: label_clone.clone(),
                })
                .expect("register page");
            runtime
                .test("/audit", Viewer::anonymous())
                .await
                .unwrap()
                .html()
                .to_owned()
        });
        let mut escaped = String::new();
        kxed_livecell::escape_text_into(&mut escaped, &label);
        let stripped = {
            let mut out = String::with_capacity(html.len());
            let mut rest = html.as_str();
            while let Some(start) = rest.find("<!--") {
                out.push_str(&rest[..start]);
                if let Some(end) = rest[start + 4..].find("-->") {
                    rest = &rest[start + 4 + end + 3..];
                } else {
                    rest = "";
                    break;
                }
            }
            out.push_str(rest);
            out
        };
        // 只数标签元素自身的文字，列设置里的「1 / 1 columns shown」等计数不是字段标签。
        let needle = format!(">{escaped}</label>");
        prop_assert_eq!(stripped.matches(&needle).count(), 1, "html={}", html);
    }

    #[test]
    fn api_tokens_paused_and_non_empty_catalog_empty_selection_never_issue_wildcard(
        pause_reason in prop_oneof![
            Just(String::new()),
            Just("   \t\n ".to_owned()),
            "[a-zA-Z0-9 _:-]{1,28}",
        ],
        ability_codes in prop::collection::btree_set("[a-z][a-z0-9:._-]{2,14}", 1..5),
        token_name in "[a-zA-Z0-9_-]{2,18}",
    ) {
        let rt = build_rt();
        let abilities: Vec<AbilityOption> = ability_codes
            .iter()
            .map(|c| AbilityOption::new(c.clone(), c.clone(), "desc"))
            .collect();
        let viewer = Viewer::authenticated("emp-1");

        let paused_svc = RecordingTokenService {
            paused_reason: Some(pause_reason.clone()),
            issued: Arc::new(Mutex::new(Vec::new())),
        };
        let paused_issued = Arc::clone(&paused_svc.issued);
        let paused_builder_svc = RecordingTokenService::default();
        let paused_builder_issued = Arc::clone(&paused_builder_svc.issued);
        let paused_abilities: Arc<[AbilityOption]> = abilities.clone().into();
        rt.block_on(async {
            let runtime = LivecellRuntime::default();
            let (s1, a1) = (paused_svc.clone(), Arc::clone(&paused_abilities));
            runtime
                .page("/tokens-paused-svc", move || {
                    ApiTokensPage::new(SharedApiTokenService::new(s1.clone()), Arc::clone(&a1))
                })
                .unwrap();
            let (s2, a2, reason) = (
                paused_builder_svc.clone(),
                Arc::clone(&paused_abilities),
                pause_reason.clone(),
            );
            runtime
                .page("/tokens-paused-builder", move || {
                    ApiTokensPage::new(SharedApiTokenService::new(s2.clone()), Arc::clone(&a2))
                        .with_token_issuance_paused(reason.clone())
                })
                .unwrap();
            for path in ["/tokens-paused-svc", "/tokens-paused-builder"] {
                let mut page = runtime.test(path, viewer.clone()).await.unwrap();
                let html = page.html();
                assert!(html.contains("API token issuance is paused"), "{html}");
                assert!(!html.contains("kxed-fly-pat-form"), "{html}");
                assert!(!html.contains("kxed-fly-pat-abilities"), "{html}");
                assert!(html.contains("Existing bot"), "{html}");
                page.submit(ACTION_ISSUE).await.unwrap();
            }
        });
        prop_assert!(paused_issued.lock().expect("lock").is_empty());
        prop_assert!(paused_builder_issued.lock().expect("lock").is_empty());

        let active_svc = RecordingTokenService::default();
        let active_issued = Arc::clone(&active_svc.issued);
        rt.block_on(async {
            let runtime = LivecellRuntime::default();
            let access = Arc::new(PropPanelAccess { service: active_svc });
            Panel::new("admin", "/admin", access)
                .page("work", "Work", || WorkPage)
                .with_api_tokens(abilities)
                .register(&runtime)
                .unwrap();
            let mut page = runtime.test("/admin/account/tokens", viewer).await.unwrap();
            page.set("field:name", token_name.as_str())
                .set("field:abilities", json!([]))
                .set("field:expires_in_days", "30");
            page.submit(ACTION_ISSUE).await.unwrap();
        });
        prop_assert!(active_issued.lock().expect("lock").is_empty());
    }

    #[test]
    fn panel_and_app_layout_reject_unsafe_launcher_urls_and_mix_sidebar_has_no_duplicate_brand(
        mode in nav_mode_strategy(),
        unsafe_url in unsafe_url_strategy(),
        safe_url in safe_url_strategy(),
        with_switcher in any::<bool>(),
        brand_name in "[a-zA-Z0-9_-]{2,14}",
    ) {
        let expected_href = format!("href=\"{safe_url}\"");

        let app_unsafe = AppLayout::make()
            .brand(Brand::make(brand_name.clone()))
            .app_launcher(unsafe_url.clone(), "Launcher")
            .render_to_string();
        prop_assert!(!app_unsafe.contains("kxed-launcher-trigger"));
        prop_assert!(!app_unsafe.to_ascii_lowercase().contains("javascript:"));
        prop_assert!(!app_unsafe.contains("href=\"//"));

        let app_safe = AppLayout::make()
            .brand(Brand::make(brand_name.clone()))
            .app_launcher(safe_url.clone(), "Launcher")
            .render_to_string();
        prop_assert!(app_safe.contains("kxed-launcher-trigger"));
        prop_assert!(app_safe.contains(&expected_href));

        let mut panel_unsafe = PanelLayout::make()
            .brand(Brand::make(brand_name.clone()))
            .app_launcher(unsafe_url, "Launcher")
            .navigation(admin_navigation().resolve_public("/admin/users"))
            .navigation_mode(mode);
        if with_switcher {
            panel_unsafe = panel_unsafe.app_switcher(PreEscaped(
                "<div class=\"prop-app-switcher\">Switcher</div>".to_owned(),
            ));
        }
        let unsafe_html = panel_unsafe.render_to_string();
        prop_assert!(!unsafe_html.contains("kxed-launcher-trigger"));
        prop_assert!(!unsafe_html.contains("kxed-sidebar-launcher-link"));
        prop_assert!(!unsafe_html.to_ascii_lowercase().contains("javascript:"));

        let mut panel_safe = PanelLayout::make()
            .brand(Brand::make(brand_name))
            .app_launcher(safe_url, "Launcher")
            .navigation(admin_navigation().resolve_public("/admin/users"))
            .navigation_mode(mode);
        if with_switcher {
            panel_safe = panel_safe.app_switcher(PreEscaped(
                "<div class=\"prop-app-switcher\">Switcher</div>".to_owned(),
            ));
        }
        let safe_html = panel_safe.render_to_string();
        prop_assert!(safe_html.contains("kxed-launcher-trigger"));
        prop_assert!(safe_html.contains(&expected_href));

        if mode == NavigationMode::Mix {
            let aside = region(&safe_html, "<aside", "</aside>");
            prop_assert!(!aside.contains("kxed-brand"));
            prop_assert!(!aside.contains("prop-app-switcher"));
        }
    }

}
