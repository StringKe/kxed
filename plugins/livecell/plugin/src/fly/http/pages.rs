use super::forms::FieldIssue;
use super::{authenticated, forms, protected, status, Failure};
use crate::fly::FlyAccounts;
use axum::{
    extract::State,
    response::{Html, IntoResponse, Redirect, Response},
};
use kxed_livecell::{
    elements::{HtmlA, HtmlP, ToHtml},
    Html as Content,
};
use kxed_livecell_fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_plugin_session::Session;
use std::sync::Arc;

pub(super) async fn login(
    State(accounts): State<Arc<FlyAccounts>>,
    session: Session,
) -> Result<Response, Failure> {
    if let Some(viewer) = accounts.current(&session).await? {
        return Ok(protected(
            Redirect::to(&accounts.home(viewer.tenant())).into_response(),
        ));
    }
    login_response(&accounts, &session, "", false, None).await
}

pub(super) async fn login_response(
    accounts: &FlyAccounts,
    session: &Session,
    username: &str,
    remember: bool,
    error: Option<AccountError>,
) -> Result<Response, Failure> {
    let page = status::page("Sign in", error).form(
        AccountForm::new(accounts.path("login"), "Sign in")
            .primary()
            .input(AccountInput::text("username", "Username", username).autocomplete("username"))
            .input(AccountInput::password("password", "Password", false))
            .input(AccountInput::checkbox("remember", "Remember me", remember)),
    );
    response(page, session, error).await
}

pub(super) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    session: Session,
) -> Result<Response, Failure> {
    let verified = super::actions::pending_verified(&accounts, &session).await?;
    challenge_response(&accounts, &session, verified, None).await
}

/// 代码已通过的挑战只差写入登录记录：不再要求输入代码，提交即重试。
pub(super) async fn challenge_response(
    accounts: &FlyAccounts,
    session: &Session,
    verified: bool,
    feedback: Option<Feedback>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let form = if verified {
        AccountForm::new(accounts.path("challenge"), "Continue signing in").primary()
    } else {
        let input = AccountInput::text("code", "Authentication or recovery code", "")
            .autocomplete("one-time-code");
        let input = match issue {
            Some(issue) => input.error(issue.message),
            None => input,
        };
        AccountForm::new(accounts.path("challenge"), "Verify")
            .primary()
            .input(input)
    };
    let page = status::page("Verify your identity", error).form(form);
    let mut reply = response(page, session, error).await?;
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

pub(super) async fn profile(
    State(accounts): State<Arc<FlyAccounts>>,
    session: Session,
) -> Result<Response, Failure> {
    profile_response(&accounts, &session, None, None).await
}

/// 账户页的失败反馈：服务端结论显示在页首，输入问题显示在对应字段旁。
pub(super) enum Feedback {
    Account(AccountError),
    Field(FieldIssue),
}

impl From<AccountError> for Feedback {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

pub(super) async fn profile_response(
    accounts: &FlyAccounts,
    session: &Session,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let mark = |input: AccountInput, form: &str, name: &str| match issue {
        Some(issue) if issue.form == form && issue.field == name => input.error(issue.message),
        _ => input,
    };
    let viewer = match authenticated(accounts, session).await {
        Ok(viewer) => viewer,
        Err(Failure(kxed_livecell_fly::account::AccountError::InvalidCredentials)) => {
            return Ok(protected(
                Redirect::to(&accounts.path("login")).into_response(),
            ));
        }
        Err(error) => return Err(error),
    };
    let profile = accounts.service()?.profile(&viewer).await?;
    let tenants = accounts.service()?.tenants(&viewer).await?;
    let notice = session.remove::<String>(super::session::NOTICE_KEY).await?;
    let page = match (error, notice) {
        (None, Some(notice)) => status::notice_page("Account", notice),
        _ => status::page("Account", error),
    };
    let mut page = page
        .child(
            HtmlP::new()
                .child(Content::text(&profile.username))
                .to_html(),
        )
        .form(
            AccountForm::new(accounts.path("profile"), "Save profile")
                .heading("Profile")
                .primary()
                .input(mark(
                    AccountInput::text(
                        "display_name",
                        "Display name",
                        display_name.unwrap_or(&profile.display_name),
                    ),
                    "profile",
                    "display_name",
                )),
        )
        .form(
            AccountForm::new(accounts.path("password"), "Change password")
                .heading("Password")
                .input(mark(
                    AccountInput::password("current_password", "Current password", false),
                    "password",
                    "current_password",
                ))
                .input(mark(
                    AccountInput::password("password", "New password", true),
                    "password",
                    "password",
                ))
                .input(mark(
                    AccountInput::password("password_confirmation", "Confirm new password", true),
                    "password",
                    "password_confirmation",
                )),
        );
    if profile.totp_enabled {
        page = page.form(
            AccountForm::new(accounts.path("totp-disable"), "Disable authenticator")
                .heading("Two-factor authentication")
                .input(mark(
                    AccountInput::password("current_password", "Current password", false),
                    "totp-disable",
                    "current_password",
                ))
                .input(mark(
                    AccountInput::text("code", "Authentication code", "")
                        .autocomplete("one-time-code"),
                    "totp-disable",
                    "code",
                )),
        );
    } else {
        page = page.form(
            AccountForm::new(accounts.path("totp-start"), "Set up authenticator")
                .heading("Two-factor authentication")
                .input(mark(
                    AccountInput::password("current_password", "Current password", false),
                    "totp-start",
                    "current_password",
                )),
        );
    }
    for tenant in tenants {
        if viewer.tenant() == Some(tenant.id.as_str()) {
            page = page.child(
                HtmlP::new()
                    .child(Content::text(&format!("Current tenant: {}", tenant.name)))
                    .to_html(),
            );
        } else {
            page = page.form(
                AccountForm::new(
                    accounts.path("tenant"),
                    format!("Switch to {}", tenant.name),
                )
                .hidden("tenant", tenant.id),
            );
        }
    }
    page = page.form(AccountForm::new(accounts.path("logout"), "Sign out"));
    if viewer.tenant().is_some() || !accounts.home(None).ends_with("/profile") {
        page = page.child(
            HtmlA::new()
                .href(accounts.home(viewer.tenant()))
                .child(Content::text("Back to panel"))
                .to_html(),
        );
    }
    let mut reply = response(page, session, error).await?;
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

pub(super) async fn render(page: AccountPage, session: &Session) -> Result<Response, Failure> {
    let csrf = forms::csrf(session).await?;
    let page = page.class("kxed-fly").style(kxed_livecell_fly::ADMIN_STYLE);
    Ok(protected(Html(page.document(&csrf)).into_response()))
}

/// 服务端结论已由 `status::page` 呈现在页首，这里只按错误种类补 HTTP 状态码。
async fn response(
    page: AccountPage,
    session: &Session,
    error: Option<AccountError>,
) -> Result<Response, Failure> {
    match error {
        Some(error) => render_error(page, session, error).await,
        None => render(page, session).await,
    }
}

pub(super) async fn render_error(
    page: AccountPage,
    session: &Session,
    error: AccountError,
) -> Result<Response, Failure> {
    let mut response = render(page, session).await?;
    Failure(error).apply(&mut response);
    Ok(response)
}
