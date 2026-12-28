use super::{Feedback, render_customized};
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{Failure, actions, forms, status};
use crate::session::Session;
use kxed_core::http::extract::State;
use kxed_core::http::response::Response;
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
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
    let page = build_challenge_page(accounts, words, verified, error, issue);
    let mut reply = render_customized(
        accounts,
        words,
        crate::livecell::fly::AccountPageKind::Challenge,
        None,
        &csrf,
        None,
        page,
    )
    .await;
    if let Some(err) = error {
        Failure(err).apply(&mut reply);
    }
    if issue.is_some() {
        *reply.status_mut() = kxed_core::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn build_challenge_page(
    accounts: &FlyAccounts,
    words: &Words,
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
            .primary()
            .main_form(),
        )
    } else {
        let mut code = AccountInput::text("code", words.t("fly-account-code-or-recovery"), "")
            .autocomplete("one-time-code")
            .required()
            .autofocus();
        if let Some(issue) = issue {
            code = code.error(words.t(issue.message));
        }
        page.form(
            AccountForm::new(accounts.path("challenge"), words.t("fly-account-verify"))
                .primary()
                .main_form()
                .input(code),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::build_challenge_page;
    use crate::livecell::fly::FlyAccounts;
    use crate::livecell::fly::http::forms::FieldIssue;
    use crate::livecell::fly::http::words::Words;
    use kxed_livecell::Viewer;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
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
        let page = build_challenge_page(&accounts, &words, false, None, None);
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
            invalid_html.contains(r#"<p id="kxed-account-0-code-error" class="kxed-error">"#),
            "{invalid_html}"
        );
    }
}
