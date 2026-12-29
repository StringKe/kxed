use super::*;
use crate::fly::account::tokens::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, IssueApiTokenRequest,
    SharedApiTokenService,
};
use crate::sdui::{RenderSsrExt, Viewer};
use std::sync::Arc;

struct StubTokenService;

impl ApiTokenService for StubTokenService {
    async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        Ok(Vec::new())
    }

    async fn issue(
        &self,
        _viewer: &Viewer,
        _request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        Err(ApiTokenError::Unavailable)
    }

    async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
        Ok(())
    }
}

#[test]
fn ability_toggles_declare_ui_extras_without_token_rows() {
    let service = SharedApiTokenService::new(StubTokenService);
    let ctx = RenderCtx::new("tokens", 0);
    let ability = || AbilityOption::new("orders.read", "Read orders", "View order records");
    for abilities in [
        Arc::from([]),
        Arc::from([ability()]),
        Arc::from([ability().group("Orders")]),
    ] {
        let state = ApiTokensPage::new(service.clone(), abilities);
        let view = page(&state, ctx);
        let rendered = view.render_with_assets();
        assert_eq!(view.render_with_assets(), rendered);
        let (html, assets) = rendered;
        let has_toggle = !state.abilities.is_empty();
        assert_eq!(html.contains("data-kxed-pat-group-toggle"), has_toggle);
        assert_eq!(
            html.contains(r#"data-kxed-size="compact-xs""#),
            has_toggle,
            "{html}"
        );
        assert_eq!(
            assets.items().iter().any(|asset| matches!(
                asset, crate::ViewAsset::Script { src, .. } if src.ends_with("/kxed-ui-extras.js")
            )),
            has_toggle,
            "{html}"
        );
    }
}

#[test]
fn issue_form_uses_inline_fields_with_and_without_abilities_and_table_wrap_is_focusable() {
    let service = SharedApiTokenService::new(StubTokenService);
    let ctx = RenderCtx::new("tokens", 0);

    for abilities in [
        Arc::from([]),
        Arc::from([AbilityOption::new(
            "orders.read",
            "Read orders",
            "View order records",
        )]),
    ] {
        let mut page_state = ApiTokensPage::new(service.clone(), abilities);
        page_state.tokens.push(ApiTokenSummary {
            id: "tok-1".to_owned(),
            name: "CI bot".to_owned(),
            abilities: vec!["*".to_owned()],
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_700_604_800,
        });
        let html = page(&page_state, ctx).render_to_string();
        let inline_pos = html
            .find("class=\"kxed-fly-pat-inline-fields\"")
            .expect("inline fields wrapper");
        let name_pos = html
            .find("id=\"kxed-fly-pat-name\"")
            .expect("token name input");
        let expiry_pos = html
            .find("id=\"kxed-fly-pat-expiry\"")
            .expect("token expiry select");
        assert!(
            inline_pos < name_pos && name_pos < expiry_pos,
            "name and expiry should be paired inside inline fields: {html}"
        );
        assert!(
            html.contains("placeholder=\"e.g. Claude MCP, CI deploy script\""),
            "{html}"
        );
        let name_label =
            &html[html.find("for=\"kxed-fly-pat-name\"").expect("name label")..name_pos];
        assert!(
            name_label.contains("kxed-required"),
            "the required name carries the asterisk: {html}"
        );
        assert!(
            html.contains("class=\"kxed-fly-pat-table-wrap\" tabindex=\"0\""),
            "{html}"
        );
    }
}

struct PausedTokenService(&'static str);

impl ApiTokenService for PausedTokenService {
    async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        Ok(Vec::new())
    }

    async fn issue(
        &self,
        _viewer: &Viewer,
        _request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        Err(ApiTokenError::IssuancePaused)
    }

    async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
        Ok(())
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        Some(self.0)
    }
}

#[test]
fn paused_issuance_hides_create_form_and_abilities_but_keeps_list_and_revoke() {
    let service = SharedApiTokenService::new(StubTokenService);
    let ctx = RenderCtx::new("tokens", 0);

    for abilities in [
        Arc::from([]),
        Arc::from([AbilityOption::new(
            "hub:mcp.read",
            "Read Hub",
            "Read IAM directory",
        )]),
    ] {
        let mut page_state = ApiTokensPage::new(service.clone(), abilities)
            .with_token_issuance_paused("MCP tools are under rollout");
        assert_eq!(
            page_state.token_issuance_paused_reason(),
            Some("MCP tools are under rollout")
        );
        page_state.tokens.push(ApiTokenSummary {
            id: "tok-1".to_owned(),
            name: "Existing bot".to_owned(),
            abilities: vec!["hub:mcp.read".to_owned()],
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_700_604_800,
        });
        let html = page(&page_state, ctx).render_to_string();
        assert!(html.contains("API token issuance is paused"), "{html}");
        assert!(html.contains("MCP tools are under rollout"), "{html}");
        assert!(!html.contains("kxed-fly-pat-form"), "{html}");
        assert!(!html.contains("id=\"kxed-fly-pat-name\""), "{html}");
        assert!(!html.contains("kxed-fly-pat-abilities"), "{html}");
        assert!(html.contains("Active API tokens"), "{html}");
        assert!(html.contains("Existing bot"), "{html}");
        assert!(
            html.contains("aria-label=\"Revoke Existing bot\""),
            "{html}"
        );
    }

    let blank_reason_page = ApiTokensPage::new(
        SharedApiTokenService::new(PausedTokenService("   ")),
        Arc::from([]),
    );
    assert_eq!(
        blank_reason_page.token_issuance_paused_reason(),
        Some("   ")
    );
    let blank_html = page(&blank_reason_page, ctx).render_to_string();
    assert!(
        blank_html.contains("API token issuance is paused"),
        "{blank_html}"
    );
    assert!(
        blank_html.contains(
            "Personal API token issuance is currently paused; existing tokens can still be viewed and revoked"
        ),
        "{blank_html}"
    );
    assert!(!blank_html.contains("kxed-fly-pat-form"), "{blank_html}");
}

#[test]
fn selected_abilities_match_the_nonempty_subsets_of_the_catalog() {
    use crate::fly::account::tokens::validate_issue_request;
    let codes = ["orders.read", "orders.edit", "users.read", "users.edit"];
    for size in 0..=codes.len() {
        let allowed: Vec<_> = codes[..size]
            .iter()
            .map(|&code| AbilityOption::new(code, code, ""))
            .collect();
        for mask in 0..(1 << codes.len()) {
            let abilities = codes
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, &code)| code.to_owned())
                .collect();
            let request = IssueApiTokenRequest {
                name: "Report".into(),
                abilities,
                expires_in_days: 1,
            };
            let expected = if (size == 0 && mask == 0) || (1..(1 << size)).contains(&mask) {
                Ok(())
            } else {
                Err(ApiTokenError::InvalidAbilities)
            };
            assert_eq!(
                validate_issue_request(&request, &allowed, 30),
                expected,
                "{size} {mask}"
            );
        }
    }
}
