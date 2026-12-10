use super::*;
use crate::fly::account::tokens::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, IssueApiTokenRequest,
    SharedApiTokenService,
};
use crate::sdui::Viewer;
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
        let html = page(&page_state, &ctx).into_string();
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
        assert!(
            html.contains("class=\"kxed-fly-pat-table-wrap\" tabindex=\"0\""),
            "{html}"
        );
    }
}
