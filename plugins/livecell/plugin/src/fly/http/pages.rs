use super::forms::FieldIssue;
use super::words::Words;
use super::{authenticated, forms, protected, status, Failure};
use crate::fly::FlyAccounts;
use axum::{
    extract::{Query, State},
    response::{Html, IntoResponse, Redirect, Response},
};
use kxed_livecell::{
    elements::{HtmlA, HtmlP, ToHtml},
    Html as Content, MessageArg,
};
use kxed_livecell_fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_plugin_session::Session;
use serde::Deserialize;
use std::sync::Arc;

/// `?return_to=` 是被拒页面带来的原地址，校验后存进 session，登录完成时回到那里；已登录时直接去。
pub(super) async fn login(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(back): Query<Back>,
) -> Result<Response, Failure> {
    let intended = back.return_to.and_then(|path| accounts.return_path(&path));
    if let Some(viewer) = accounts.current(&session).await? {
        let target = intended.unwrap_or_else(|| accounts.home(viewer.tenant()));
        return Ok(protected(Redirect::to(&target).into_response()));
    }
    if let Some(path) = intended {
        session.insert(super::session::INTENDED_KEY, path).await?;
        session.save().await?;
    }
    login_response(&accounts, &words, &session, "", false, None).await
}

pub(super) async fn login_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    username: &str,
    remember: bool,
    error: Option<AccountError>,
) -> Result<Response, Failure> {
    let t = |key: &str| words.t(key);
    let page = status::page(words, "fly-account-sign-in", error).form(
        AccountForm::new(accounts.path("login"), t("fly-account-sign-in"))
            .primary()
            .input(
                AccountInput::text("username", t("fly-account-username"), username)
                    .autocomplete("username")
                    .required(),
            )
            .input(AccountInput::current_password("password", t("fly-account-password")).required())
            .input(AccountInput::checkbox(
                "remember",
                t("fly-account-remember"),
                remember,
            )),
    );
    response(page, session, error).await
}

pub(super) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
) -> Result<Response, Failure> {
    let verified = super::actions::pending_verified(&accounts, &session).await?;
    challenge_response(&accounts, &words, &session, verified, None).await
}

/// 代码已通过的挑战只差写入登录记录：不再要求输入代码，提交即重试。
pub(super) async fn challenge_response(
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
    let t = |key: &str| words.t(key);
    let form = if verified {
        AccountForm::new(
            accounts.path("challenge"),
            t("fly-account-continue-signing-in"),
        )
        .primary()
    } else {
        let input = AccountInput::text("code", t("fly-account-code-or-recovery"), "")
            .autocomplete("one-time-code")
            .required();
        let input = match issue {
            Some(issue) => input.error(t(issue.message)),
            None => input,
        };
        AccountForm::new(accounts.path("challenge"), t("fly-account-verify"))
            .primary()
            .input(input)
    };
    let page = status::page(words, "fly-account-verify-title", error).form(form);
    let mut reply = response(page, session, error).await?;
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

#[derive(Deserialize)]
pub(super) struct Back {
    return_to: Option<String>,
}

/// 后台顶栏菜单的退出入口：Livecell 页面拿不到账户表单的 CSRF token，GET 只给确认表单，退出仍由 POST 完成。
pub(super) async fn logout(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(back): Query<Back>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(protected(
            Redirect::to(&accounts.path("login")).into_response(),
        ));
    };
    let back = back_link(&accounts, &words, &viewer, back.return_to.as_deref());
    let page = status::page(&words, "fly-account-sign-out", None)
        .form(AccountForm::new(accounts.path("logout"), words.t("fly-account-sign-out")).primary())
        .child(back);
    render(page, &session).await
}

/// 确认页的「返回」：顶栏菜单带来的站内地址通过校验时回到那一页，否则回到当前租户的后台首页。
pub(super) fn back_link(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
) -> Content {
    let href = return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(viewer.tenant()));
    HtmlA::new()
        .href(href)
        .child(Content::text(&words.t("fly-account-back-to-panel")))
        .to_html()
}

pub(super) async fn profile(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
) -> Result<Response, Failure> {
    profile_response(&accounts, &words, &session, None, None).await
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
    words: &Words,
    session: &Session,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let t = |key: &str| words.t(key);
    let mark = |input: AccountInput, form: &str, name: &str| match issue {
        Some(issue) if issue.form == form && issue.field == name => input.error(t(issue.message)),
        _ => input,
    };
    let password = |name: &'static str, key: &str, form: &str, new: bool| {
        let input = if new {
            AccountInput::new_password(name, t(key))
        } else {
            AccountInput::current_password(name, t(key))
        };
        mark(input.required(), form, name)
    };
    let viewer = match authenticated(accounts, session).await {
        Ok(viewer) => viewer,
        Err(Failure(kxed_livecell_fly::account::AccountError::SignedOut)) => {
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
        (None, Some(notice)) => status::notice_page(words, "fly-account-title", &notice),
        _ => status::page(words, "fly-account-title", error),
    };
    let display_name = display_name.unwrap_or(&profile.display_name);
    let mut page = page
        .child(
            HtmlP::new()
                .child(Content::text(&profile.username))
                .to_html(),
        )
        .form(
            AccountForm::new(accounts.path("profile"), t("fly-account-save-profile"))
                .heading(t("fly-account-profile"))
                .primary()
                .input(mark(
                    AccountInput::text("display_name", t("fly-account-display-name"), display_name)
                        .required(),
                    "profile",
                    "display_name",
                )),
        )
        .form(
            AccountForm::new(accounts.path("password"), t("fly-account-change-password"))
                .heading(t("fly-account-password"))
                .input(password(
                    "current_password",
                    "fly-account-current-password",
                    "password",
                    false,
                ))
                .input(password(
                    "password",
                    "fly-account-new-password",
                    "password",
                    true,
                ))
                .input(password(
                    "password_confirmation",
                    "fly-account-confirm-password",
                    "password",
                    true,
                )),
        );
    let current = "fly-account-current-password";
    page = page.form(if profile.totp_enabled {
        AccountForm::new(accounts.path("totp-disable"), t("fly-account-totp-disable"))
            .heading(t("fly-account-two-factor"))
            .input(password("current_password", current, "totp-disable", false))
            .input(mark(
                AccountInput::text("code", t("fly-account-code"), "")
                    .autocomplete("one-time-code")
                    .required(),
                "totp-disable",
                "code",
            ))
    } else {
        AccountForm::new(accounts.path("totp-start"), t("fly-account-totp-start"))
            .heading(t("fly-account-two-factor"))
            .input(password("current_password", current, "totp-start", false))
    });
    // 租户组只放可切换的租户，标题与当前租户写在组内第一张表单上；没有别的租户时当前租户写进会话组。
    let (current, others): (Vec<_>, Vec<_>) = tenants
        .into_iter()
        .partition(|tenant| viewer.tenant() == Some(tenant.id.as_str()));
    let mut current = current.into_iter().next().map(|tenant| {
        let name = [("tenant", MessageArg::from(tenant.name))];
        words.t_with("fly-account-current-tenant", &name)
    });
    for (index, tenant) in others.into_iter().enumerate() {
        let name = [("tenant", MessageArg::from(tenant.name.clone()))];
        let switch = words.t_with("fly-account-switch-tenant", &name);
        let form = AccountForm::new(accounts.path("tenant"), switch).hidden("tenant", tenant.id);
        page = page.form(match (index, current.take()) {
            (0, Some(line)) => form.heading(t("fly-account-tenants")).note(line),
            (0, None) => form.heading(t("fly-account-tenants")),
            _ => form.continues(),
        });
    }
    let logout = AccountForm::new(accounts.path("logout"), t("fly-account-sign-out"))
        .heading(t("fly-account-session"));
    page = page.form(match current {
        Some(line) => logout.note(line),
        None => logout,
    });
    if viewer.tenant().is_some() || !accounts.home(None).ends_with("/profile") {
        page = page.child(
            HtmlA::new()
                .href(accounts.home(viewer.tenant()))
                .child(Content::text(&t("fly-account-back-to-panel")))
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
