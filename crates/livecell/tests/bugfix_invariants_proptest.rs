#![cfg(feature = "fly")]

use kxed_livecell::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, ApiTokensPage,
    IssueApiTokenRequest, IssuedApiToken, SharedApiTokenService, ACTION_ISSUE,
};
use kxed_livecell::fly::{AccountLinks, Panel, PanelAccess};
use kxed_livecell::sdui::{
    Alert, AlertKind, AppLayout, Badge, Brand, Collapse, CollapsePanel, Color, CustomFilter,
    FilterOption, FiltersLayout, Indicator, MemoryRecords, Navigation, NavigationGroup,
    NavigationItem, NavigationMode, NumberFormatter, PanelLayout, Progress, RingProgress,
    RingSection, Schema, SchemaRender, SecretInput, Section, Select, SelectFilter, SelectOption,
    SemiCircleProgress, Slider, Table, TableQuery, TableState, TextColumn, TextInput, Textarea,
    Viewer, COLLAPSE_FIELD_ROOT, SECRET_EXISTING_SENTINEL, SECTION_FIELD_ROOT,
};
use kxed_livecell::url::is_safe_href;
use kxed_livecell::{
    escape_attr_into, escape_text_into, is_safe_attr_name, ClientKind, ClientMessage,
    ComponentUpdate, LiveComponent, LivecellRuntime, PreEscaped, ProtocolError, RenderCtx,
    RenderSink, PROTOCOL_VERSION,
};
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

    #[test]
    fn html_text_and_attr_escaping_neutralize_markup_and_attribute_breakouts(
        payload in prop::collection::vec(
            prop_oneof![
                Just("<script>alert(1)</script>".to_owned()),
                Just("\" onmouseover=\"alert(1)".to_owned()),
                Just("' onclick='x".to_owned()),
                Just("&amp;&lt;<>\"'".to_owned()),
                Just("</textarea><img src=x onerror=alert(1)>".to_owned()),
                "[a-zA-Z0-9 _:-]{1,10}",
            ],
            1..5,
        ).prop_map(|parts| parts.join("")),
    ) {
        let mut text_out = String::new();
        escape_text_into(&mut text_out, &payload);
        prop_assert!(!text_out.contains('<'));
        prop_assert!(!text_out.contains('>'));

        let mut attr_out = String::new();
        escape_attr_into(&mut attr_out, &payload);
        prop_assert!(!attr_out.contains('<'));
        prop_assert!(!attr_out.contains('>'));
        prop_assert!(!attr_out.contains('"'));
        prop_assert!(!attr_out.contains('\''));

        let badge_html = Badge::make(payload.clone()).render_to_string();
        prop_assert!(!badge_html.contains("<script>"));
        prop_assert!(!badge_html.contains("onerror=alert(1)>"));

        let input_html = TextInput::make("title")
            .label(payload.clone())
            .value(payload)
            .render_to_string();
        prop_assert!(!input_html.contains("<script>"));
        let input_tag = region(&input_html, "<input", ">");
        prop_assert!(!input_tag.contains("\" onmouseover=\""));
    }

    #[test]
    fn safe_url_rejects_obfuscated_dangerous_schemes_and_protocol_relative_urls(
        unsafe_url in unsafe_url_strategy(),
        safe_url in safe_url_strategy(),
        ws_prefix in prop_oneof![Just(""), Just(" "), Just("\t"), Just(" \n ")],
        frag in "[a-zA-Z0-9_-]{1,12}",
    ) {
        let prefixed = format!("{ws_prefix}{unsafe_url}");
        let anchor = format!("#{frag}");
        let query = format!("?q={frag}");
        prop_assert!(!is_safe_href(&prefixed));
        prop_assert!(is_safe_href(&safe_url));
        prop_assert!(is_safe_href(&anchor));
        prop_assert!(is_safe_href(&query));
    }

    #[test]
    fn safe_attr_name_rejects_injection_characters_and_accepts_valid_html_attrs(
        prefix in prop_oneof![Just("data-"), Just("aria-"), Just("x-"), Just("")],
        valid_body in "[a-z][a-z0-9_-]{0,16}",
        bad_char in prop_oneof![Just(' '), Just('='), Just('>'), Just('/'), Just('"'), Just('\''), Just('\n')],
        tail in "[a-z]{0,6}",
    ) {
        let valid = format!("{prefix}{valid_body}");
        prop_assert!(is_safe_attr_name(&valid), "expected valid attr: {valid}");
        prop_assert!(!is_safe_attr_name(""));
        let injected = format!("{valid}{bad_char}{tail}");
        prop_assert!(!is_safe_attr_name(&injected), "expected rejected attr: {injected}");
    }

    #[test]
    fn textarea_rcdata_never_emits_raw_closing_tag_or_html_comments(
        body in prop::collection::vec(
            prop_oneof![
                Just("</textarea>".to_owned()),
                Just("</TEXTAREA><script>alert(1)</script>".to_owned()),
                Just("<!-- comment -->".to_owned()),
                Just("a & b < c > d".to_owned()),
                "[a-zA-Z0-9 \n_-]{1,12}",
            ],
            1..5,
        ).prop_map(|parts| parts.join("")),
    ) {
        let html = Textarea::make("notes").value(body.clone()).render_to_string();
        let textarea_start = html.find("<textarea").expect("textarea open");
        let after_open = &html[textarea_start..];
        let content_start = after_open.find('>').expect("textarea tag end") + 1;
        let content_end = after_open.find("</textarea>").expect("textarea close");
        let inner = &after_open[content_start..content_end];

        let mut expected = String::new();
        escape_text_into(&mut expected, &body);
        prop_assert_eq!(inner, expected.as_str());
        prop_assert!(!inner.contains("<!--"));
        prop_assert!(!inner.to_ascii_lowercase().contains("</textarea>"));
        prop_assert!(!html.contains("<script>alert(1)</script>"));
    }

    #[test]
    fn secret_input_never_leaks_existing_secret_into_html_value(
        secret in "[A-Za-z0-9_!@#$%^*()-]{8,32}",
        use_sentinel in any::<bool>(),
    ) {
        let stored_value = if use_sentinel {
            SECRET_EXISTING_SENTINEL.to_owned()
        } else {
            secret.clone()
        };
        let state = json!({ "api_key": stored_value });
        let html = build_rt().block_on(async {
            struct SecretPage {
                state: Value,
            }
            impl LiveComponent for SecretPage {
                fn schema_state(&self) -> Value {
                    self.state.clone()
                }
                fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
                    ctx.render(
                        Schema::new().component(SecretInput::make("api_key").revealable()),
                        sink,
                    );
                }
            }
            let runtime = LivecellRuntime::default();
            let st = state.clone();
            runtime
                .page("/secret", move || SecretPage { state: st.clone() })
                .unwrap();
            runtime
                .test("/secret", Viewer::anonymous())
                .await
                .unwrap()
                .html()
                .to_owned()
        });
        prop_assert!(html.contains("type=\"password\"") || html.contains("reveal ? 'text' : 'password'"));
        prop_assert!(!html.contains(&secret), "secret leaked into html");
        prop_assert!(!html.contains(SECRET_EXISTING_SENTINEL), "sentinel leaked into html");
    }

    #[test]
    fn section_and_collapse_state_keys_never_produce_numeric_store_segments_or_break_alpine(
        raw_key in prop_oneof![
            "[0-9]{1,6}",
            Just(String::new()),
            Just("   ".to_owned()),
            Just("a'b\"c/d.e$f".to_owned()),
            "[a-zA-Z0-9_.'\" /:-]{1,16}",
        ],
        panel_key in prop_oneof![
            "[0-9]{1,5}",
            Just(String::new()),
            Just("p'1\"2".to_owned()),
            "[a-zA-Z0-9_-]{1,10}",
        ],
    ) {
        let section_html = Section::make(raw_key.clone())
            .collapsible()
            .render_to_string();
        let section_prefix = format!("{SECTION_FIELD_ROOT}.");
        let after_sec = section_html
            .split(&section_prefix)
            .nth(1)
            .expect("section $set path");
        let sec_seg = after_sec
            .split(['\'', '&', '"', ',', ')'])
            .next()
            .expect("section segment");
        prop_assert!(!sec_seg.is_empty());
        prop_assert!(!sec_seg.bytes().all(|b| b.is_ascii_digit()));
        prop_assert!(sec_seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')));

        let collapse_html = Collapse::make(raw_key)
            .panel(CollapsePanel::make(panel_key, "Panel"))
            .render_to_string();
        let collapse_prefix = format!("{COLLAPSE_FIELD_ROOT}.");
        let after_col = collapse_html
            .split(&collapse_prefix)
            .nth(1)
            .expect("collapse $set path");
        let col_path = after_col
            .split(['\'', '&', '"', ',', ')'])
            .next()
            .expect("collapse path");
        let mut parts = col_path.split('.');
        let group_seg = parts.next().expect("group segment");
        let panel_seg = parts.next().expect("panel segment");
        prop_assert!(parts.next().is_none());
        for seg in [group_seg, panel_seg] {
            prop_assert!(!seg.is_empty());
            prop_assert!(!seg.bytes().all(|b| b.is_ascii_digit()));
            prop_assert!(seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')));
        }
    }

    #[test]
    fn number_formatter_and_progress_components_clamp_non_finite_and_out_of_range_values(
        value in prop_oneof![
            Just(f64::NAN),
            Just(f64::INFINITY),
            Just(f64::NEG_INFINITY),
            Just(-0.0_f64),
            -1_000_000.0_f64..1_000_000.0_f64,
        ],
        precision in 0_u8..=4,
    ) {
        let num_html = NumberFormatter::make(value)
            .precision(precision)
            .render_to_string();
        prop_assert!(!num_html.contains("NaN"), "num_html={num_html}");
        prop_assert!(!num_html.contains("inf"), "num_html={num_html}");

        let prog_html = Progress::make(value).render_to_string();
        prop_assert!(!prog_html.contains("NaN"), "prog_html={prog_html}");
        prop_assert!(!prog_html.contains("inf%"), "prog_html={prog_html}");
        prop_assert!(!prog_html.contains("Infinity"), "prog_html={prog_html}");
        if let Some(val_str) = extract_attr_values(&prog_html, "aria-valuenow=\"").first() {
            let parsed: f64 = val_str.parse().expect("valid aria-valuenow number");
            prop_assert!((0.0..=100.0).contains(&parsed), "out of range: {parsed}");
        }

        let ring_html = RingProgress::make([RingSection::new(value, Color::Primary, "Quota")])
            .render_to_string();
        prop_assert!(!ring_html.contains("NaN"), "ring_html={ring_html}");
        prop_assert!(!ring_html.contains("inf%"), "ring_html={ring_html}");
        prop_assert!(!ring_html.contains("Infinity"), "ring_html={ring_html}");

        let semi_html = SemiCircleProgress::make(value).render_to_string();
        prop_assert!(!semi_html.contains("NaN"), "semi_html={semi_html}");
        prop_assert!(!semi_html.contains("inf%"), "semi_html={semi_html}");
        prop_assert!(!semi_html.contains("Infinity"), "semi_html={semi_html}");
    }

    #[test]
    fn indicator_enforces_max_cap_and_zero_visibility_contract(
        count in 0_u64..=5000,
        max in 1_u64..=500,
        show_zero in any::<bool>(),
    ) {
        let mut indicator = Indicator::make(Badge::make("Inbox"))
            .value(count)
            .max(max);
        if show_zero {
            indicator = indicator.with_zero();
        }
        let html = indicator.render_to_string();
        if count == 0 && !show_zero {
            prop_assert!(!html.contains("kxed-indicator-badge"), "html={html}");
        } else {
            prop_assert!(html.contains("kxed-indicator-badge"), "html={html}");
            let expected = if count > max {
                format!("{max}+")
            } else {
                count.to_string()
            };
            prop_assert!(html.contains(&format!(">{expected}<")), "expected {expected} in {html}");
        }
    }

    #[test]
    fn alert_preserves_semantic_aria_role_body_wrapping_and_closable_state(
        kind in prop_oneof![
            Just(AlertKind::Success),
            Just(AlertKind::Info),
            Just(AlertKind::Warning),
            Just(AlertKind::Error),
        ],
        title in unicode_label_strategy(),
        desc in prop::option::of(unicode_label_strategy()),
        closable in any::<bool>(),
        banner in any::<bool>(),
    ) {
        let mut alert = Alert::make(kind, title.clone());
        if let Some(d) = &desc {
            alert = alert.description(d.clone());
        }
        if closable {
            alert = alert.closable();
        }
        if banner {
            alert = alert.banner();
        }
        let html = alert.render_to_string();
        let expected_role = match kind {
            AlertKind::Warning | AlertKind::Error => "role=\"alert\"",
            AlertKind::Success | AlertKind::Info => "role=\"status\"",
        };
        prop_assert!(html.contains(expected_role), "html={html}");
        prop_assert!(html.contains("kxed-alert-body"), "html={html}");
        prop_assert!(!html.contains("<script>"), "html={html}");
        prop_assert_eq!(html.contains("kxed-alert-close"), closable);
        prop_assert_eq!(html.contains("kxed-alert-banner"), banner);
        prop_assert_eq!(html.contains("kxed-alert-description"), desc.is_some());
    }

    #[test]
    fn readonly_and_disabled_fields_preserve_lock_attributes_across_controls(
        name in "[a-z][a-z0-9_]{1,10}",
        val in "[a-zA-Z0-9_-]{1,12}",
        is_readonly in any::<bool>(),
        is_disabled in any::<bool>(),
    ) {
        let mut ti = TextInput::make(name.clone()).value(val.clone());
        let mut ta = Textarea::make(name.clone()).value(val.clone());
        let mut sl = Slider::make(name.clone()).min("0").max("100").value("42");
        if is_readonly {
            ti = ti.readonly();
            ta = ta.readonly();
            sl = sl.readonly();
        }
        if is_disabled {
            ti = ti.disabled();
            ta = ta.disabled();
            sl = sl.disabled();
        }
        let ti_html = ti.render_to_string();
        let ta_html = ta.render_to_string();
        let sl_html = sl.render_to_string();

        for html in [&ti_html, &ta_html] {
            if is_readonly {
                prop_assert!(html.contains("readonly"), "missing readonly in {html}");
            }
            if is_disabled {
                prop_assert!(html.contains("disabled"), "missing disabled in {html}");
            }
        }
        if is_readonly && !is_disabled {
            prop_assert!(
                sl_html.contains("data-readonly") || sl_html.contains("aria-readonly") || sl_html.contains("readonly"),
                "missing readonly marker on slider: {sl_html}"
            );
        }
        if is_disabled {
            prop_assert!(sl_html.contains("disabled"), "missing disabled on slider: {sl_html}");
        }
    }

    #[test]
    fn table_pagination_and_empty_state_invariants_hold_for_arbitrary_bounds(
        total in 0_usize..=45,
        per_page in 1_u32..=20,
        requested_page in 0_u32..=30,
    ) {
        let records: Vec<Value> = (0..total)
            .map(|i| json!({ "id": format!("row-{i}"), "name": format!("Item {i}") }))
            .collect();
        let query = TableQuery::new()
            .with_per_page(per_page)
            .with_page(requested_page);
        let html = build_rt().block_on(async {
            struct PagedTable {
                state: TableState,
            }
            impl LiveComponent for PagedTable {
                fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
                    ctx.render(
                        Table::make(&self.state)
                            .column(TextColumn::make("id"))
                            .column(TextColumn::make("name")),
                        sink,
                    );
                }
            }
            let runtime = LivecellRuntime::default();
            let recs = records.clone();
            let q = query.clone();
            runtime
                .page("/paged", move || PagedTable {
                    state: TableState::new("paged", MemoryRecords::new(recs.clone()))
                        .with_defaults(q.clone()),
                })
                .unwrap();
            runtime
                .test("/paged", Viewer::anonymous())
                .await
                .unwrap()
                .html()
                .to_owned()
        });
        let rendered_rows = html.matches("data-kxed-row-key=\"").count();
        prop_assert!(rendered_rows <= per_page as usize, "rows={rendered_rows} > per_page={per_page}");
        prop_assert!(rendered_rows <= total, "rows={rendered_rows} > total={total}");
        if total == 0 {
            prop_assert_eq!(rendered_rows, 0);
        }
    }

    #[test]
    fn protocol_client_message_roundtrips_and_enforces_version_and_limit_guards(
        connection in "[a-z0-9_-]{4,16}",
        page in "[a-z0-9_-]{4,16}",
        csrf in "[a-zA-Z0-9_-]{8,24}",
        event_id in "[a-z0-9_-]{4,16}",
        revision in 0_u64..1000,
        bad_version in (0_u16..100).prop_filter("not current version", |v| *v != PROTOCOL_VERSION),
        path in "[a-z][a-z0-9_.]{1,16}",
        val in "[a-zA-Z0-9 _-]{0,24}",
    ) {
        let valid = ClientMessage {
            version: PROTOCOL_VERSION,
            connection: connection.clone(),
            page: page.clone(),
            guard: None,
            csrf: csrf.clone(),
            revision,
            event_id: event_id.clone(),
            kind: ClientKind::Event,
            target: "submit".to_owned(),
            payload: Value::Null,
            updates: vec![ComponentUpdate {
                path,
                value: Value::String(val),
            }],
            calls: Vec::new(),
            last_applied_seq: None,
        };
        let bytes = serde_json::to_vec(&valid).expect("serialize valid ClientMessage");
        let decoded = ClientMessage::decode(&bytes).expect("decode valid ClientMessage");
        prop_assert_eq!(decoded, valid.clone());

        let mut wrong_ver = valid.clone();
        wrong_ver.version = bad_version;
        let wrong_bytes = serde_json::to_vec(&wrong_ver).unwrap();
        prop_assert!(matches!(
            ClientMessage::decode(&wrong_bytes),
            Err(ProtocolError::UnsupportedVersion(v)) if v == bad_version
        ));

        let mut empty_conn = valid.clone();
        empty_conn.connection.clear();
        let empty_bytes = serde_json::to_vec(&empty_conn).unwrap();
        prop_assert!(matches!(
            ClientMessage::decode(&empty_bytes),
            Err(ProtocolError::EmptyField("connection"))
        ));

        let too_large = matches!(
            ClientMessage::decode_with_limits(&bytes, 16, 64),
            Err(ProtocolError::MessageTooLarge { limit: 16 })
        );
        prop_assert!(too_large, "expected MessageTooLarge");
    }
}
