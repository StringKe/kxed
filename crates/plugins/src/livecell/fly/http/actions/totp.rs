use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, qr, redirect, Failure, FlyAccounts, Words};
use crate::auth::RevokeScope;
use crate::livecell::fly::http::status;
use crate::session::Session;
use axum::http::StatusCode;
use axum::response::Response;
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_livecell::Viewer;
use kxed_livecell::{
    elements::{HtmlDiv, HtmlLi, HtmlP, HtmlPre, HtmlUl, ToHtml},
    Html,
};
use serde::{Deserialize, Serialize};

/// 保存在当前会话里的待确认 TOTP 登记展示态：输错一次性验证码后仍完整保留二维码、密钥与恢复码。
#[derive(Clone, Serialize, Deserialize)]
struct PendingTotpDisplay {
    subject: String,
    secret: String,
    uri: String,
    recovery_codes: Vec<String>,
}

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
            let display = PendingTotpDisplay {
                subject: viewer.subject().unwrap_or_default().to_owned(),
                secret: enrollment.secret,
                uri: enrollment.uri,
                recovery_codes: enrollment.recovery_codes,
            };
            session
                .insert(super::session::PENDING_TOTP_KEY, &display)
                .await?;
            session.save().await?;
            let page = enrollment_page(accounts, words, Some(&display), None, None);
            let csrf = forms::csrf(session).await?;
            Ok(pages::render_workspace_with_csrf(
                accounts,
                words,
                viewer,
                None,
                &words.t("fly-account-totp-enable"),
                status::AccountSection::Profile,
                page,
                &csrf,
                &[],
                None,
            )
            .await)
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
                Ok(()) => {
                    let _ = session.remove_value(super::session::PENDING_TOTP_KEY).await;
                }
                Err(Feedback::Account(error)) => {
                    let display = load_pending_display(session, viewer).await;
                    let page =
                        enrollment_page(accounts, words, display.as_ref(), None, Some(error));
                    let csrf = forms::csrf(session).await?;
                    let mut response = pages::render_workspace_with_csrf(
                        accounts,
                        words,
                        viewer,
                        None,
                        &words.t("fly-account-totp-enable"),
                        status::AccountSection::Profile,
                        page,
                        &csrf,
                        &[],
                        None,
                    )
                    .await;
                    Failure(error).apply(&mut response);
                    return Ok(response);
                }
                Err(Feedback::Field(issue)) => {
                    let display = load_pending_display(session, viewer).await;
                    let page =
                        enrollment_page(accounts, words, display.as_ref(), Some(issue), None);
                    let csrf = forms::csrf(session).await?;
                    let mut response = pages::render_workspace_with_csrf(
                        accounts,
                        words,
                        viewer,
                        None,
                        &words.t("fly-account-totp-enable"),
                        status::AccountSection::Profile,
                        page,
                        &csrf,
                        &[],
                        None,
                    )
                    .await;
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
    let clear = accounts.clear_stateless_cookie(Some(viewer));
    Ok(super::attach_cookie(
        signed_out(accounts, session, notice).await?,
        clear,
    ))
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

async fn load_pending_display(session: &Session, viewer: &Viewer) -> Option<PendingTotpDisplay> {
    let subject = viewer.subject()?;
    let display = session
        .get::<PendingTotpDisplay>(super::session::PENDING_TOTP_KEY)
        .await
        .ok()??;
    (display.subject == subject).then_some(display)
}

fn enrollment_page(
    accounts: &FlyAccounts,
    words: &Words,
    display: Option<&PendingTotpDisplay>,
    issue: Option<FieldIssue>,
    error: Option<AccountError>,
) -> AccountPage {
    let mut page = status::page(words, "fly-account-totp-enable", error);
    if let Some(display) = display {
        let text = |key: &str| {
            HtmlP::new()
                .class("kxed-account-note")
                .child(Html::text(&words.t(key)))
                .to_html()
        };
        let codes = HtmlUl::new()
            .class("kxed-recovery-codes")
            .children(display.recovery_codes.iter().map(|code| {
                HtmlLi::new()
                    .class("kxed-recovery-code")
                    .child(Html::text(code))
                    .to_html()
            }))
            .to_html();
        page = page.child(text("fly-account-totp-instructions"));
        if let Some(svg) = qr::render_svg(&display.uri, &words.t("fly-account-totp-enable")) {
            page = page.child(HtmlDiv::new().class("kxed-totp-qr").child(svg).to_html());
        }
        page = page
            .child(HtmlPre::new().child(Html::text(&display.secret)).to_html())
            .child(HtmlPre::new().child(Html::text(&display.uri)).to_html())
            .child(text("fly-account-recovery-codes"))
            .child(codes);
    }
    page.form(confirmation_form(accounts, words, issue))
}

fn confirmation_form(
    accounts: &FlyAccounts,
    words: &Words,
    issue: Option<FieldIssue>,
) -> AccountForm {
    let input = AccountInput::text("code", words.t("fly-account-code"), "")
        .autocomplete("one-time-code")
        .inputmode("numeric")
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
