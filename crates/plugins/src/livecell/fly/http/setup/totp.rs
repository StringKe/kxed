use super::{SetupQuery, continue_to_compliance, finish_redirect, resolve_and_sync_target};
use crate::livecell::fly::http::actions::{
    PENDING_TOTP_DISPLAY_TTL_SECS, PendingTotpDisplay, append_enrollment_material,
    confirmation_form, load_pending_display, refresh_current_session, revoke_with_notice,
};
use crate::livecell::fly::http::forms::{self, FieldIssue, PostedForm};
use crate::livecell::fly::http::pages::{Feedback, render_customized, sign_in_again};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{Failure, authenticated, session, status};
use crate::livecell::fly::{AccountPageKind, FlyAccounts};
use crate::session::Session;
use kxed_core::RequestScheme;
use kxed_core::http::extract::{Query, State};
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountError, AccountPage};
use kxed_livecell::sdui::Alert;
use std::sync::Arc;

pub(in crate::livecell::fly::http) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    request_scheme: Option<kxed_core::http::extract::Extension<RequestScheme>>,
    Query(query): Query<SetupQuery>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(sign_in_again(
            &accounts,
            query.return_to.as_deref().or(query.next.as_deref()),
            &headers,
        ));
    };
    let target = resolve_and_sync_target(
        &accounts,
        &session,
        &headers,
        query.next.as_deref(),
        query.return_to.as_deref(),
    )
    .await?;
    let state = accounts.service()?.compliance_state(&viewer).await?;
    if state.must_change_password {
        return Ok(continue_to_compliance(
            &accounts.path("password/setup"),
            None,
        ));
    }
    if state.totp_enabled || !accounts.is_totp_required(&viewer).await? {
        return finish_redirect(
            &accounts,
            &session,
            &viewer,
            (&headers, request_scheme.map(|ext| ext.0)),
            &words,
            target,
            None,
        )
        .await;
    }
    let display = ensure_pending_display(&accounts, &session, &viewer, false).await?;
    render_setup_page(
        &accounts,
        &words,
        &session,
        viewer,
        &display,
        target.as_deref(),
        None,
        None,
    )
    .await
}

pub(in crate::livecell::fly::http) async fn submit(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    request_scheme: Option<kxed_core::http::extract::Extension<RequestScheme>>,
    PostedForm(fields): PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let viewer = authenticated(&accounts, &session).await?;
    let state = accounts.service()?.compliance_state(&viewer).await?;
    if state.must_change_password {
        return Ok(continue_to_compliance(
            &accounts.path("password/setup"),
            None,
        ));
    }
    let target = resolve_and_sync_target(
        &accounts,
        &session,
        &headers,
        fields.next.as_deref(),
        fields.return_to.as_deref(),
    )
    .await?;
    if state.totp_enabled || !accounts.is_totp_required(&viewer).await? {
        return finish_redirect(
            &accounts,
            &session,
            &viewer,
            (&headers, request_scheme.map(|ext| ext.0)),
            &words,
            target,
            None,
        )
        .await;
    }
    let limit = accounts.installed()?.config.max_credential_bytes;
    let code = match fields.field(&fields.code, "totp-setup", "code", limit) {
        Ok(code) => code,
        Err(issue) => {
            let display = ensure_pending_display(&accounts, &session, &viewer, false).await?;
            return render_setup_page(
                &accounts,
                &words,
                &session,
                viewer,
                &display,
                target.as_deref(),
                Some(Feedback::Field(issue)),
                None,
            )
            .await;
        }
    };
    match accounts.service()?.confirm_totp(&viewer, code).await {
        Ok(()) => {
            let _ = session.remove_value(session::PENDING_TOTP_KEY).await;
        }
        Err(AccountError::Conflict) => {
            // 待确认密钥过期时自动重新生成并提示用户重新扫码
            let display = ensure_pending_display(&accounts, &session, &viewer, true).await?;
            return render_setup_page(
                &accounts,
                &words,
                &session,
                viewer,
                &display,
                target.as_deref(),
                None,
                Some("fly-account-totp-setup-expired"),
            )
            .await;
        }
        Err(error) => {
            let display = ensure_pending_display(&accounts, &session, &viewer, false).await?;
            return render_setup_page(
                &accounts,
                &words,
                &session,
                viewer,
                &display,
                target.as_deref(),
                Some(Feedback::Account(error)),
                None,
            )
            .await;
        }
    }
    let Some((refreshed_viewer, sso_cookie)) = refresh_current_session(
        &accounts,
        &session,
        &viewer,
        vec!["pwd".to_owned(), "otp".to_owned()],
        target.as_deref(),
    )
    .await?
    else {
        return revoke_with_notice(
            &accounts,
            &session,
            &viewer,
            "fly-account-totp-enabled-relogin",
        )
        .await;
    };
    finish_redirect(
        &accounts,
        &session,
        &refreshed_viewer,
        (&headers, request_scheme.map(|ext| ext.0)),
        &words,
        target,
        sso_cookie,
    )
    .await
}

async fn ensure_pending_display(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    force_regenerate: bool,
) -> Result<PendingTotpDisplay, Failure> {
    let now = crate::livecell::fly::sso_stateless::now_unix().unwrap_or(0);
    if !force_regenerate
        && let Some(existing) = load_pending_display(session, viewer).await
        && existing.expires_at > now
    {
        return Ok(existing);
    }
    let enrollment = accounts.service()?.begin_forced_totp(viewer).await?;
    let display = PendingTotpDisplay {
        subject: viewer.subject().unwrap_or_default().to_owned(),
        secret: enrollment.secret,
        uri: enrollment.uri,
        recovery_codes: enrollment.recovery_codes,
        expires_at: now.saturating_add(PENDING_TOTP_DISPLAY_TTL_SECS),
    };
    session.insert(session::PENDING_TOTP_KEY, &display).await?;
    session.save().await?;
    Ok(display)
}

#[allow(clippy::too_many_arguments)]
async fn render_setup_page(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: Viewer,
    display: &PendingTotpDisplay,
    target: Option<&str>,
    feedback: Option<Feedback>,
    warning_key: Option<&'static str>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let csrf = forms::csrf(session).await?;
    let page = build_totp_setup_page(accounts, words, display, target, error, issue, warning_key);
    let mut reply = render_customized(
        accounts,
        words,
        AccountPageKind::TotpSetup,
        Some(viewer),
        &csrf,
        target,
        page,
    )
    .await;
    if let Some(err) = error {
        Failure(err).apply(&mut reply);
    }
    if issue.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    if warning_key.is_some() {
        *reply.status_mut() = StatusCode::CONFLICT;
    }
    Ok(reply)
}

fn build_totp_setup_page(
    accounts: &FlyAccounts,
    words: &Words,
    display: &PendingTotpDisplay,
    target: Option<&str>,
    error: Option<AccountError>,
    issue: Option<FieldIssue>,
    warning_key: Option<&'static str>,
) -> AccountPage {
    let mut page = status::page(words, "fly-account-totp-setup-title", error)
        .subheading(words.t("fly-account-totp-setup-note"));
    if let Some(key) = warning_key {
        page = status::with(page, Alert::warning(words.t(key)));
    }
    let page = append_enrollment_material(page, words, Some(display), false);
    page.form(confirmation_form(
        accounts.path("totp/setup"),
        words.t("fly-account-totp-setup-submit"),
        words,
        issue,
        target,
    ))
}
