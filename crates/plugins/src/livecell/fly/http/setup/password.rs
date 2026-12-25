use super::{SetupQuery, continue_to_compliance, finish_redirect, resolve_and_sync_target};
use crate::livecell::fly::http::actions::{refresh_current_session, revoke_with_notice};
use crate::livecell::fly::http::forms::{self, FieldIssue, PostedForm};
use crate::livecell::fly::http::pages::{Feedback, render_customized, sign_in_again};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{Failure, authenticated, status};
use crate::livecell::fly::{AccountPageKind, FlyAccounts};
use crate::session::Session;
use kxed_core::RequestScheme;
use kxed_core::http::extract::{Query, State};
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::fly::account::{
    AccountError, AccountForm, AccountInput, AccountLifecycleEvent, AccountPage, account_id,
};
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
    if !state.must_change_password {
        if let Some(required) = accounts.pending_compliance_redirect(&viewer).await? {
            return Ok(continue_to_compliance(&required, None));
        }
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
    render_setup_page(&accounts, &words, &session, viewer, target.as_deref(), None).await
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
    // 严格要求有效已登录会话（同时校验 session 与 security_stamp）
    let viewer = authenticated(&accounts, &session).await?;
    // 严格要求账号确实处于 must_change_password 状态，拒绝普通已登录用户免旧密码改密
    let state = accounts.service()?.compliance_state(&viewer).await?;
    if !state.must_change_password {
        return Err(Failure(AccountError::Denied));
    }
    let target = resolve_and_sync_target(
        &accounts,
        &session,
        &headers,
        fields.next.as_deref(),
        fields.return_to.as_deref(),
    )
    .await?;
    let limit = accounts.installed()?.config.max_credential_bytes;
    let password = match setup_password_fields(&fields, limit) {
        Ok(password) => password,
        Err(issue) => {
            return render_setup_page(
                &accounts,
                &words,
                &session,
                viewer,
                target.as_deref(),
                Some(Feedback::Field(issue)),
            )
            .await;
        }
    };
    // 改密前快照原会话的已认证因子（例如先通过 TOTP 再强制改密时保留 "otp"）。
    let mut refreshed_amr = vec!["pwd".to_owned()];
    if let (Ok(installed), Some(sid)) = (accounts.installed(), viewer.auth_session())
        && let Ok(Some(meta)) = installed.auth.session(sid).await
    {
        for method in meta.amr {
            if !refreshed_amr.iter().any(|existing| existing == &method) {
                refreshed_amr.push(method);
            }
        }
    }
    if let Err(error) = accounts
        .service()?
        .complete_forced_password_change(&viewer, password)
        .await
    {
        if matches!(error, AccountError::Denied | AccountError::SignedOut) {
            return Err(Failure(error));
        }
        return render_setup_page(
            &accounts,
            &words,
            &session,
            viewer,
            target.as_deref(),
            Some(Feedback::Account(error)),
        )
        .await;
    }
    if let Some(user_id) = viewer.subject().and_then(account_id) {
        accounts
            .emit_lifecycle(AccountLifecycleEvent::PasswordChanged { user_id })
            .await;
    }
    // 改密已轮换 security_stamp：撤销所有其他会话并为当前会话重签，保持登录。
    let Some((refreshed_viewer, sso_cookie)) = refresh_current_session(
        &accounts,
        &session,
        &viewer,
        refreshed_amr,
        target.as_deref(),
    )
    .await?
    else {
        return revoke_with_notice(&accounts, &session, &viewer, "fly-account-password-changed")
            .await;
    };
    if let Some(required) = accounts
        .pending_compliance_redirect(&refreshed_viewer)
        .await?
    {
        return Ok(continue_to_compliance(&required, sso_cookie));
    }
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

fn setup_password_fields(fields: &forms::Fields, limit: usize) -> Result<&str, FieldIssue> {
    let password = fields.field(&fields.password, "password-setup", "password", limit)?;
    if fields.password_confirmation.as_deref() != Some(password) {
        return Err(FieldIssue::new(
            "password-setup",
            "password_confirmation",
            "fly-account-password-mismatch",
        ));
    }
    Ok(password)
}

async fn render_setup_page(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: kxed_livecell::Viewer,
    target: Option<&str>,
    feedback: Option<Feedback>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let csrf = forms::csrf(session).await?;
    let page = build_password_setup_page(accounts, words, target, error, issue);
    let mut reply = render_customized(
        accounts,
        words,
        AccountPageKind::PasswordSetup,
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
    Ok(reply)
}

fn build_password_setup_page(
    accounts: &FlyAccounts,
    words: &Words,
    target: Option<&str>,
    error: Option<AccountError>,
    issue: Option<FieldIssue>,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let mark = |input: AccountInput, name: &str| match issue {
        Some(issue) if issue.field == name => input.error(t(issue.message)),
        _ => input,
    };
    let new_pwd = mark(
        AccountInput::new_password("password", t("fly-account-new-password"))
            .reveal_labels(
                t("fly-account-password-show"),
                t("fly-account-password-hide"),
            )
            .helper(t("fly-account-password-hint"))
            .required()
            .autofocus(),
        "password",
    );
    let confirm_pwd = mark(
        AccountInput::new_password("password_confirmation", t("fly-account-confirm-password"))
            .reveal_labels(
                t("fly-account-password-show"),
                t("fly-account-password-hide"),
            )
            .required(),
        "password_confirmation",
    );
    let mut form = AccountForm::new(
        accounts.path("password/setup"),
        t("fly-account-password-setup-submit"),
    )
    .primary()
    .main_form()
    .input(new_pwd)
    .input(confirm_pwd);
    if let Some(next) = target {
        form = form.hidden("next", next);
    }
    status::page(words, "fly-account-password-setup-title", error)
        .subheading(t("fly-account-password-setup-note"))
        .form(form)
}
