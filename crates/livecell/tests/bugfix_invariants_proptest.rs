#![cfg(feature = "fly")]

use kxed_livecell::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, ApiTokensPage,
    IssueApiTokenRequest, IssuedApiToken, SharedApiTokenService, ACTION_ISSUE,
};
use kxed_livecell::fly::{AccountLinks, Panel, PanelAccess};
use kxed_livecell::sdui::{
    AppLayout, Brand, CustomFilter, FilterOption, FiltersLayout, MemoryRecords, Navigation,
    NavigationGroup, NavigationItem, NavigationMode, PanelLayout, Schema, SchemaRender, Select,
    SelectFilter, SelectOption, Table, TableState, TextColumn, TextInput, Viewer,
};
use kxed_livecell::{LiveComponent, LivecellRuntime, PreEscaped, RenderCtx, RenderSink};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

fn extract_attr_values(html: &str, attr_prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(attr_prefix) {
        let after = &rest[pos + attr_prefix.len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        out.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    out
}

fn region<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html.find(start).expect("region start");
    let rest = &html[from..];
    let len = rest.find(end).expect("region end") + end.len();
    &rest[..len]
}

fn option_pair_strategy() -> impl Strategy<Value = (String, String)> {
    (
        prop_oneof![
            Just("alpha".to_owned()),
            Just("beta".to_owned()),
            Just("gamma".to_owned()),
            "[a-z][a-z0-9_-]{1,8}",
        ],
        "[a-zA-Z0-9 _-]{1,14}",
    )
}

fn unicode_label_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("对象".to_owned()),
            Just("A&B".to_owned()),
            Just("<script>".to_owned()),
            Just("x\"y'z".to_owned()),
            Just("🔍状态".to_owned()),
            "[a-zA-Z0-9_-]{1,6}",
        ],
        1..4,
    )
    .prop_map(|parts| parts.join(" "))
    .prop_filter("non-empty trimmed label", |s| !s.trim().is_empty())
}

fn admin_navigation() -> Navigation {
    Navigation::new()
        .group(NavigationGroup::make("运营").items([
            NavigationItem::make("订单", "/orders"),
            NavigationItem::make("用户", "/admin/users"),
        ]))
        .group(NavigationGroup::make("系统").items([NavigationItem::make("审计", "/admin/audit")]))
}

struct SelectPage {
    static_opts: Vec<(String, String)>,
    async_state: Value,
}

impl LiveComponent for SelectPage {
    fn schema_state(&self) -> Value {
        self.async_state.clone()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let select = Select::make("tenant")
            .options(
                self.static_opts
                    .iter()
                    .map(|(v, l)| SelectOption::new(v.clone(), l.clone())),
            )
            .options_async(|_| async { Ok(Vec::new()) });
        ctx.render(Schema::new().component(select), sink);
    }
}

struct SelectFilterPage {
    table: TableState,
    static_opts: Vec<(String, String)>,
    async_state: Value,
}

impl LiveComponent for SelectFilterPage {
    fn schema_state(&self) -> Value {
        self.async_state.clone()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let filter = SelectFilter::make("status")
            .options(
                self.static_opts
                    .iter()
                    .map(|(v, l)| FilterOption::new(v.clone(), l.clone())),
            )
            .options_async(|_| async { Ok(Vec::new()) });
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("id"))
                .filter(filter),
            sink,
        );
    }
}

struct CustomFilterPage {
    table: TableState,
    label: String,
}

impl LiveComponent for CustomFilterPage {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let outer = self.label.clone();
        let inner = self.label.clone();
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("id"))
                .filters_layout(FiltersLayout::Panel)
                .filter(CustomFilter::bound(outer, ["entity"], move |filter| {
                    Schema::new().component(
                        TextInput::make(filter.field_name("entity")).label(inner.clone()),
                    )
                })),
            sink,
        );
    }
}

struct WorkPage;

impl LiveComponent for WorkPage {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("Workbench");
    }
}

#[derive(Clone, Default)]
struct RecordingTokenService {
    paused_reason: Option<String>,
    issued: Arc<Mutex<Vec<IssueApiTokenRequest>>>,
}

impl ApiTokenService for RecordingTokenService {
    async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        Ok(vec![ApiTokenSummary {
            id: "tok-existing".to_owned(),
            name: "Existing bot".to_owned(),
            abilities: vec!["hub:mcp.read".to_owned()],
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_700_604_800,
        }])
    }

    async fn issue(
        &self,
        _viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        self.issued.lock().expect("lock").push(request.clone());
        Ok(IssuedApiToken {
            summary: ApiTokenSummary {
                id: "tok-issued".to_owned(),
                name: request.name,
                abilities: request.abilities,
                created_at: 1_700_000_000,
                last_used_at: None,
                expires_at: 1_700_604_800,
            },
            plain_token: "kxed_pat_stub".to_owned(),
        })
    }

    async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
        Ok(())
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.paused_reason.as_deref()
    }
}

struct PropPanelAccess {
    service: RecordingTokenService,
}

impl PanelAccess for PropPanelAccess {
    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
        Ok(viewer.is_authenticated())
    }

    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: "/account/profile".into(),
            sessions: "/account/sessions".into(),
            logout: "/account/logout".into(),
            tenant: "/account/tenant".into(),
            stop_impersonating: "/account/stop-impersonating".into(),
        })
    }

    fn api_tokens(&self) -> Option<SharedApiTokenService> {
        Some(SharedApiTokenService::new(self.service.clone()))
    }
}

fn unsafe_url_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("javascript:{s}")),
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("  JaVaScRiPt:{s}")),
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("java\tscript:{s}")),
        "[a-z0-9]{1,10}".prop_map(|s| format!("//{s} evil/path")),
        Just("//".to_owned()),
        "[a-z0-9]{1,10}".prop_map(|s| format!("data:text/html,{s}")),
        "[a-z0-9]{1,10}".prop_map(|s| format!("vbscript:{s}")),
    ]
}

fn safe_url_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-z0-9_-][a-z0-9/_-]{0,13}".prop_map(|path| format!("/{path}")),
        "[a-z0-9-]{2,10}".prop_map(|host| format!("https://{host}.example.com/apps")),
        "[a-z0-9-]{2,10}".prop_map(|host| format!("http://{host}.example.com/apps")),
    ]
}

fn nav_mode_strategy() -> impl Strategy<Value = NavigationMode> {
    prop_oneof![
        Just(NavigationMode::Side),
        Just(NavigationMode::Top),
        Just(NavigationMode::Mix),
    ]
}

fn build_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("rt")
}

fn extract_non_empty_values(html: &str) -> Vec<String> {
    extract_attr_values(html, "data-kxed-value=\"")
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect()
}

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
        for values in [
            extract_non_empty_values(&select_html),
            extract_non_empty_values(&filter_html),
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
        let needle = format!(">{escaped}</");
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
