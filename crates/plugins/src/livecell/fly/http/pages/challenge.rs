use super::Feedback;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{actions, forms, protected, status, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::{
    extract::State,
    response::{Html, IntoResponse, Response},
};
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountPage};
use kxed_livecell::{
    elements::{HtmlButton, HtmlDiv, HtmlForm, HtmlInput, HtmlLabel, HtmlP, HtmlSpan, ToHtml},
    Html as Content,
};
use std::sync::Arc;

pub(in crate::livecell::fly::http) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
) -> Result<Response, Failure> {
    let verified = actions::pending_verified(&accounts, &session).await?;
    challenge_response(&accounts, &words, &session, verified, None).await
}

/// 代码已通过的挑战只差写入登录记录：不再要求输入代码，提交即重试。
pub(in crate::livecell::fly::http) async fn challenge_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    verified: bool,
    feedback: Option<Feedback>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let csrf = forms::csrf(session).await?;
    let page = build_challenge_page(accounts, words, &csrf, verified, error, issue);
    let page = match accounts
        .customize_page(
            crate::livecell::fly::AccountPageKind::Challenge,
            None,
            words.locale().as_str(),
            &csrf,
            None,
            page,
        )
        .await
    {
        crate::livecell::fly::AccountPageOutcome::Page(page) => *page,
        crate::livecell::fly::AccountPageOutcome::Response(response) => {
            return Ok(protected(response));
        }
    };
    let mut reply = protected(Html(words.render_account_page(page, &csrf)).into_response());
    if let Some(err) = error {
        Failure(err).apply(&mut reply);
    }
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn build_challenge_page(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    verified: bool,
    error: Option<AccountError>,
    issue: Option<forms::FieldIssue>,
) -> AccountPage {
    let page = status::page(words, "fly-account-verify-title", error);
    if verified {
        page.form(
            AccountForm::new(
                accounts.path("challenge"),
                words.t("fly-account-continue-signing-in"),
            )
            .primary(),
        )
    } else {
        page.child(challenge_code_form(accounts, words, csrf, issue))
    }
}

fn challenge_code_form(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    issue: Option<forms::FieldIssue>,
) -> Content {
    let t = |key: &str| words.t(key);
    let submit_label = t("fly-account-verify");
    let field_id = "kxed-account-0-code";
    let error_id = "kxed-account-0-code-error";
    let mut input = HtmlInput::new()
        .class("kxed-input")
        .attr("type", "text")
        .attr("name", "code")
        .attr("id", field_id)
        .attr("autocomplete", "one-time-code")
        .attr("maxlength", "4096")
        .attr("required", "")
        .attr("aria-required", "true")
        .autofocus(true)
        .attr("value", "");
    if issue.is_some() {
        input = input
            .attr("aria-invalid", "true")
            .attr("aria-describedby", error_id);
    }
    let label = HtmlLabel::new()
        .attr("for", field_id)
        .class("kxed-label")
        .child(Content::text(&t("fly-account-code-or-recovery")))
        .child(
            HtmlSpan::new()
                .class("kxed-required")
                .attr("aria-hidden", "true")
                .child(Content::text(" *")),
        );
    let mut field = HtmlDiv::new().class("kxed-field");
    if issue.is_some() {
        field = field.class("kxed-field-invalid");
    }
    field = field
        .child(label)
        .child(HtmlDiv::new().class("kxed-input-wrap").child(input));
    if let Some(issue) = issue {
        field = field.child(
            HtmlP::new()
                .attr("id", error_id)
                .class("kxed-error")
                .child(Content::text(&t(issue.message))),
        );
    }
    HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("challenge"))
        .class("kxed-account-form")
        .attr("aria-label", &submit_label)
        .attr("data-kxed-submit-guard", "true")
        .child(
            HtmlInput::new()
                .attr("type", "hidden")
                .attr("name", "csrf")
                .attr("value", csrf),
        )
        .child(field)
        .child(
            HtmlButton::new()
                .attr("type", "submit")
                .class("kxed-button kxed-color-primary")
                .child(Content::text(&submit_label)),
        )
        .to_html()
}

#[cfg(test)]
mod tests {
    use super::build_challenge_page;
    use crate::livecell::fly::http::forms::FieldIssue;
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use kxed_livecell::Viewer;
    use std::sync::Arc;

    struct DummyService;

    impl AccountService for DummyService {
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(AccountError::SignedOut)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Ok(Vec::new())
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    #[test]
    fn challenge_page_omits_numeric_inputmode_and_autofocuses_code_input() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let page = build_challenge_page(&accounts, &words, "csrf-tok", false, None, None);
        let html = words.render_account_page(page, "csrf-tok");

        let code_idx = html.find(r#"name="code""#).expect("code input");
        let tag_start = html[..code_idx].rfind('<').expect("input tag start");
        let tag_end = code_idx + html[code_idx..].find('>').expect("input tag end");
        let code_tag = &html[tag_start..=tag_end];

        assert!(
            !code_tag.contains(r#"inputmode="numeric""#),
            "2FA challenge input must not force numeric inputmode: {code_tag}"
        );
        assert!(
            code_tag.contains("autofocus"),
            "2FA challenge input must have autofocus: {code_tag}"
        );
        assert!(
            code_tag.contains(r#"autocomplete="one-time-code""#),
            "{code_tag}"
        );
        assert!(html.contains(r#"data-kxed-submit-guard="true""#), "{html}");

        let invalid_page = build_challenge_page(
            &accounts,
            &words,
            "csrf-tok",
            false,
            None,
            Some(FieldIssue::new(
                "challenge",
                "code",
                "fly-account-field-required",
            )),
        );
        let invalid_html = words.render_account_page(invalid_page, "csrf-tok");
        assert!(
            invalid_html.contains(r#"aria-invalid="true""#),
            "{invalid_html}"
        );
        assert!(
            invalid_html.contains(r#"aria-describedby="kxed-account-0-code-error""#),
            "{invalid_html}"
        );
        assert!(
            invalid_html.contains("kxed-field-invalid"),
            "{invalid_html}"
        );
    }
}
