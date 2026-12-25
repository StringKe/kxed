#![cfg(feature = "fly")]

use kxed_livecell::fly::account::{
    ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_DISMISS_TOKEN,
    ACTION_ISSUE, AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary,
    IssueApiTokenRequest, IssuedApiToken, MAX_API_TOKEN_NAME_CHARS, SharedApiTokenService,
    expiry_choices, is_valid_api_token_name, validate_ability_catalog, validate_issue_request,
};
use kxed_livecell::fly::{AccountLinks, Panel, PanelAccess};
use kxed_livecell::{LiveComponent, LivecellRuntime, Locale, MountError, RenderCtx, Viewer};
use serde_json::json;
use std::sync::{Arc, Mutex};

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        "Workbench"
    }
}

#[derive(Default)]
struct MemoryTokens {
    state: Mutex<State>,
    max_days: u32,
}

#[derive(Default)]
struct State {
    next: u64,
    issue_calls: usize,
    records: Vec<(String, ApiTokenSummary)>,
}

impl MemoryTokens {
    fn with_max_days(max_days: u32) -> Self {
        Self {
            state: Mutex::default(),
            max_days,
        }
    }

    fn issue_calls(&self) -> usize {
        self.state.lock().unwrap().issue_calls
    }
}

impl ApiTokenService for MemoryTokens {
    async fn list(&self, viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        let subject = viewer.subject().ok_or(ApiTokenError::SignedOut)?;
        let state = self.state.lock().unwrap();
        Ok(state
            .records
            .iter()
            .filter(|(owner, _)| owner == subject)
            .map(|(_, summary)| summary.clone())
            .collect())
    }

    async fn issue(
        &self,
        viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        if viewer.impersonator().is_some() {
            return Err(ApiTokenError::ImpersonationForbidden);
        }
        let subject = viewer.subject().ok_or(ApiTokenError::SignedOut)?;
        let mut state = self.state.lock().unwrap();
        state.issue_calls += 1;
        state.next += 1;
        let id = format!("tok-{}", state.next);
        let summary = ApiTokenSummary {
            id: id.clone(),
            name: request.name,
            abilities: request.abilities,
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_700_000_000 + i64::from(request.expires_in_days) * 86_400,
        };
        state.records.push((subject.to_owned(), summary.clone()));
        Ok(IssuedApiToken {
            summary,
            plain_token: format!("kxt2_test_{id}.secret-once-only"),
        })
    }

    async fn revoke(&self, viewer: &Viewer, token_id: &str) -> Result<(), ApiTokenError> {
        let subject = viewer.subject().ok_or(ApiTokenError::SignedOut)?;
        let mut state = self.state.lock().unwrap();
        let pos = state
            .records
            .iter()
            .position(|(owner, summary)| owner == subject && summary.id == token_id)
            .ok_or(ApiTokenError::NotFound)?;
        state.records.remove(pos);
        Ok(())
    }

    fn max_expiry_days(&self) -> u32 {
        self.max_days
    }
}

struct TestAccess {
    tokens: Option<Arc<MemoryTokens>>,
}

impl PanelAccess for TestAccess {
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
        self.tokens
            .as_ref()
            .map(|tokens| SharedApiTokenService::new(tokens.clone()))
    }
}

fn sample_abilities() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("reports:read", "Read reports", "Query dashboard reports"),
        AbilityOption::new("events:write", "Write events", "Ingest analytics events"),
    ]
}

#[test]
fn domain_validators_enforce_name_ability_expiry_and_redacted_debug() {
    let max_name = "a".repeat(MAX_API_TOKEN_NAME_CHARS);
    let over_name = "a".repeat(MAX_API_TOKEN_NAME_CHARS + 1);
    let over_utf8 = "中".repeat(43);
    assert!(is_valid_api_token_name("CI Deploy") && is_valid_api_token_name(&max_name));
    for bad in [
        "",
        " leading",
        "trailing ",
        "line\nbreak",
        "zero\u{200B}width",
        over_name.as_str(),
        over_utf8.as_str(),
    ] {
        assert!(!is_valid_api_token_name(bad), "{bad:?}");
    }

    let catalog = sample_abilities();
    assert!(validate_ability_catalog(&catalog).is_ok());
    assert!(validate_ability_catalog(&[]).is_ok());
    assert!(
        validate_ability_catalog(&[
            AbilityOption::new("dup", "A", ""),
            AbilityOption::new("dup", "B", ""),
        ])
        .is_err()
    );
    assert!(validate_ability_catalog(&[AbilityOption::new("bad code", "A", "")]).is_err());

    let empty_abilities = IssueApiTokenRequest {
        name: "Default Full".into(),
        abilities: vec![],
        expires_in_days: 30,
    };
    assert_eq!(
        validate_issue_request(&empty_abilities, &catalog, 90),
        Err(ApiTokenError::InvalidAbilities)
    );
    assert!(validate_issue_request(&empty_abilities, &[], 90).is_ok());
    let forged_empty_catalog = IssueApiTokenRequest {
        name: "Bot".into(),
        abilities: vec!["admin:all".into()],
        expires_in_days: 30,
    };
    assert_eq!(
        validate_issue_request(&forged_empty_catalog, &[], 90),
        Err(ApiTokenError::InvalidAbilities)
    );

    let forged = IssueApiTokenRequest {
        name: "Bot".into(),
        abilities: vec!["admin:all".into()],
        expires_in_days: 30,
    };
    assert_eq!(
        validate_issue_request(&forged, &catalog, 90),
        Err(ApiTokenError::InvalidAbilities)
    );
    let expired = IssueApiTokenRequest {
        name: "Bot".into(),
        abilities: vec!["reports:read".into()],
        expires_in_days: 91,
    };
    assert_eq!(
        validate_issue_request(&expired, &catalog, 90),
        Err(ApiTokenError::InvalidExpiry)
    );
    assert_eq!(expiry_choices(7), vec![7]);
    assert_eq!(expiry_choices(90), vec![7, 30, 90]);
    assert_eq!(expiry_choices(365), vec![7, 30, 90, 365]);

    let issued = IssuedApiToken {
        summary: ApiTokenSummary {
            id: "1".into(),
            name: "Bot".into(),
            abilities: vec!["reports:read".into()],
            created_at: 1,
            last_used_at: None,
            expires_at: 2,
        },
        plain_token: "kxt2_user_topsecret".into(),
    };
    let debug = format!("{issued:?}");
    assert!(!debug.contains("kxt2_user_topsecret"), "{debug}");
    assert!(debug.contains("[redacted]"), "{debug}");
}

#[tokio::test]
async fn disabled_by_default_leaves_navigation_user_menu_and_routes_untouched() {
    let runtime = LivecellRuntime::default();
    let access = Arc::new(TestAccess {
        tokens: Some(Arc::new(MemoryTokens::with_max_days(90))),
    });
    Panel::new("admin", "/admin", access)
        .page("work", "Workbench", || Work)
        .register(&runtime)
        .unwrap();

    let viewer = Viewer::authenticated("alice");
    let work = runtime
        .mount("/admin/work", None, viewer.clone())
        .await
        .unwrap();
    let html = work.html.as_str();
    assert!(!html.contains("/admin/account/tokens"), "{html}");
    assert!(!html.contains("API tokens"), "{html}");

    let missing = runtime
        .mount("/admin/account/tokens", None, viewer)
        .await
        .unwrap();
    assert!(missing.html.contains("Page not found"));
}

#[test]
fn invalid_catalog_or_missing_service_fails_panel_registration() {
    let runtime = LivecellRuntime::default();
    let without_service = Arc::new(TestAccess { tokens: None });
    let err = Panel::new("admin", "/admin", without_service)
        .with_api_tokens(sample_abilities())
        .register(&runtime)
        .unwrap_err();
    assert_eq!(err, MountError::InvalidPath);

    let with_service = Arc::new(TestAccess {
        tokens: Some(Arc::new(MemoryTokens::with_max_days(90))),
    });
    let err = Panel::new("admin", "/admin", with_service)
        .with_api_tokens(vec![AbilityOption::new("bad code", "A", "")])
        .register(&runtime)
        .unwrap_err();
    assert_eq!(err, MountError::InvalidPath);
}

#[tokio::test]
async fn livecell_pat_page_issue_once_refresh_no_leak_whitelist_impersonation_and_revoke() {
    let tokens = Arc::new(MemoryTokens::with_max_days(90));
    let access = Arc::new(TestAccess {
        tokens: Some(tokens.clone()),
    });
    let runtime = LivecellRuntime::default();
    let catalog = kxed_livecell::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work)
        .with_api_tokens(sample_abilities())
        .register(&runtime)
        .unwrap();

    let alice = Viewer::authenticated("alice").with_tenant("acme");
    let bob = Viewer::authenticated("bob").with_tenant("acme");

    let pat_url = "/t/acme/account/tokens";
    let work = runtime.test("/t/acme/work", alice.clone()).await.unwrap();
    assert!(work.html().contains(pat_url) && work.html().contains("API tokens"));

    let zh_locale = Locale::parse("zh-CN").unwrap();
    let zh = runtime
        .test_localized(pat_url, alice.clone(), zh_locale)
        .await
        .unwrap();
    assert!(zh.html().contains("创建 API 令牌") && zh.html().contains("暂无有效 API 令牌"));

    let mut page = runtime.test(pat_url, alice.clone()).await.unwrap();
    assert!(!page.html().contains("<select"), "{}", page.html());
    assert!(page.html().contains("data-livecell-custom-select=\"\""));
    assert!(page.html().contains("role=\"combobox\""));
    assert!(page.html().contains("role=\"listbox\""));
    page.set("field:name", "Empty Abilities")
        .set("field:abilities", json!([]))
        .set("field:expires_in_days", "30");
    page.submit(ACTION_ISSUE).await.unwrap();
    assert_eq!(tokens.issue_calls(), 0);
    assert!(
        page.html()
            .contains("Select at least one ability from the allowed catalog")
    );

    page.set("field:name", "Forge Attempt")
        .set("field:abilities", json!(["evil:root"]))
        .set("field:expires_in_days", "30");
    page.submit(ACTION_ISSUE).await.unwrap();
    assert_eq!(tokens.issue_calls(), 0);
    assert!(
        page.html()
            .contains("Select at least one ability from the allowed catalog")
    );

    page.set("field:name", "MCP Client")
        .set("field:abilities", json!(["reports:read"]))
        .set("field:expires_in_days", "30");
    page.submit(ACTION_ISSUE).await.unwrap();
    assert_eq!(tokens.issue_calls(), 1);
    let plain = "kxt2_test_tok-1.secret-once-only";
    assert!(page.html().contains(plain), "{}", page.html());
    assert!(
        page.html()
            .contains(&format!("data-livecell-copy=\"{plain}\""))
    );
    assert!(
        page.html()
            .contains("You will not be able to see this token again")
    );

    let reloaded = runtime.test(pat_url, alice.clone()).await.unwrap();
    assert!(!reloaded.html().contains(plain), "{}", reloaded.html());
    assert!(reloaded.html().contains("MCP Client") && reloaded.html().contains("Read reports"));

    page.call(ACTION_DISMISS_TOKEN, []).await.unwrap();
    assert!(!page.html().contains(plain));

    let acting = alice.clone().with_impersonator("root");
    let mut impersonated = runtime.test(pat_url, acting).await.unwrap();
    assert!(impersonated.html().contains("while acting as another user"));
    impersonated
        .set("field:name", "Sneaky")
        .set("field:abilities", json!(["reports:read"]))
        .set("field:expires_in_days", "7");
    impersonated.submit(ACTION_ISSUE).await.unwrap();
    assert_eq!(tokens.issue_calls(), 1);

    let mut bob_page = runtime.test(pat_url, bob).await.unwrap();
    assert!(!bob_page.html().contains("MCP Client"));
    bob_page
        .call(ACTION_CONFIRM_REVOKE, [json!("tok-1")])
        .await
        .unwrap();
    assert!(
        bob_page
            .html()
            .contains("does not exist or has already been revoked")
    );

    page.call(ACTION_ASK_REVOKE, [json!("tok-1")])
        .await
        .unwrap();
    assert!(page.html().contains("Revoke this token?"));
    page.call(ACTION_CANCEL_REVOKE, []).await.unwrap();
    assert!(page.html().contains("MCP Client"));
    page.call(ACTION_ASK_REVOKE, [json!("tok-1")])
        .await
        .unwrap();
    page.call(ACTION_CONFIRM_REVOKE, [json!("tok-1")])
        .await
        .unwrap();
    assert!(!page.html().contains("MCP Client") && page.html().contains("No active API tokens"));
}
