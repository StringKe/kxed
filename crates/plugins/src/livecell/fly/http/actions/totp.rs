use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, redirect, Failure, FlyAccounts, Words};
use crate::auth::RevokeScope;
use crate::livecell::fly::http::status;
use crate::session::Session;
use axum::http::StatusCode;
use axum::response::Response;
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_livecell::Viewer;
use kxed_livecell::{
    elements::{HtmlLi, HtmlP, HtmlPre, HtmlUl, ToHtml},
    Html,
};

pub(super) async fn action(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: &Viewer,
    fields: &forms::Fields,
    action: &str,
    limit: usize,
) -> Result<Response, Failure> {
    match action {
        "totp-start" => {
            let result = match fields.field(
                &fields.current_password,
                "totp-start",
                "current_password",
                limit,
            ) {
                Ok(password) => accounts
                    .service()?
                    .begin_totp(viewer, password)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            let enrollment = match result {
                Ok(enrollment) => enrollment,
                Err(feedback) => {
                    return pages::profile_response(accounts, words, session, Some(feedback), None)
                        .await
                }
            };
            let text = |key: &str| {
                HtmlP::new()
                    .class("kxed-account-note")
                    .child(Html::text(&words.t(key)))
                    .to_html()
            };
            let codes = HtmlUl::new()
                .class("kxed-recovery-codes")
                .children(enrollment.recovery_codes.iter().map(|code| {
                    HtmlLi::new()
                        .class("kxed-recovery-code")
                        .child(Html::text(code))
                        .to_html()
                }))
                .to_html();
            let page = status::page(words, "fly-account-totp-enable", None)
                .child(text("fly-account-totp-instructions"))
                .child(
                    HtmlPre::new()
                        .child(Html::text(&enrollment.secret))
                        .to_html(),
                )
                .child(HtmlPre::new().child(Html::text(&enrollment.uri)).to_html())
                .child(text("fly-account-recovery-codes"))
                .child(codes)
                .form(confirmation_form(accounts, words, None));
            pages::render(page, session).await
        }
        "totp-confirm" => {
            let result = match fields.field(&fields.code, "totp-confirm", "code", limit) {
                Ok(code) => accounts
                    .service()?
                    .confirm_totp(viewer, code)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            match result {
                Ok(()) => {}
                Err(Feedback::Account(error)) => {
                    let page = confirmation(accounts, words, None, Some(error));
                    return pages::render_error(page, session, error).await;
                }
                Err(Feedback::Field(issue)) => {
                    let page = confirmation(accounts, words, Some(issue), None);
                    let mut response = pages::render(page, session).await?;
                    *response.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
                    return Ok(response);
                }
            }
            revoke(accounts, session, viewer, "fly-account-totp-enabled").await
        }
        "totp-disable" => {
            let result = match disable_fields(fields, limit) {
                Ok((password, code)) => accounts
                    .service()?
                    .disable_totp(viewer, password, code)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            if let Err(feedback) = result {
                return pages::profile_response(accounts, words, session, Some(feedback), None)
                    .await;
            }
            revoke(accounts, session, viewer, "fly-account-totp-disabled").await
        }
        _ => Err(Failure(AccountError::Denied)),
    }
}

/// 凭据变更已提交，新安全戳让此前签发的 session 验证失败（plugins/auth/docs/AUTH.md 撤销合同）：撤销与登出只是清理，失败记日志后仍按成功转登录页，否则用户会以为改动没有生效。
/// `notice` 是登录页显示一次的结果文案 key，写进退出后的 session。
pub(super) async fn revoke(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    notice: &'static str,
) -> Result<Response, Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
    let auth = &accounts.installed()?.auth;
    if let Err(error) = auth.revoke(subject, RevokeScope::All).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but revoking the other sessions failed");
    }
    if let Err(error) = auth.logout(session).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but signing out the current session failed");
    }
    signed_out(accounts, session, notice).await
}

/// 退出已清空 session，内置登录模式下把结果提示写进新的匿名 session 供登录页读出后删除。
pub(super) async fn signed_out(
    accounts: &FlyAccounts,
    session: &Session,
    notice: &'static str,
) -> Result<Response, Failure> {
    if !accounts.uses_external_login() {
        session.insert(super::session::NOTICE_KEY, notice).await?;
        session.save().await?;
    }
    Ok(redirect(&accounts.login_path()))
}

fn disable_fields(fields: &forms::Fields, limit: usize) -> Result<(&str, &str), FieldIssue> {
    let password = fields.field(
        &fields.current_password,
        "totp-disable",
        "current_password",
        limit,
    )?;
    let code = fields.field(&fields.code, "totp-disable", "code", limit)?;
    Ok((password, code))
}

fn confirmation(
    accounts: &FlyAccounts,
    words: &Words,
    issue: Option<FieldIssue>,
    error: Option<AccountError>,
) -> AccountPage {
    status::page(words, "fly-account-totp-enable", error)
        .form(confirmation_form(accounts, words, issue))
}

fn confirmation_form(
    accounts: &FlyAccounts,
    words: &Words,
    issue: Option<FieldIssue>,
) -> AccountForm {
    let input = AccountInput::text("code", words.t("fly-account-code"), "")
        .autocomplete("one-time-code")
        .required();
    let input = match issue {
        Some(issue) => input.error(words.t(issue.message)),
        None => input,
    };
    AccountForm::new(
        accounts.path("totp-confirm"),
        words.t("fly-account-totp-confirm"),
    )
    .primary()
    .input(input)
}
