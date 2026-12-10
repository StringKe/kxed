use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, qr, redirect, Failure, FlyAccounts, Words};
use crate::auth::RevokeScope;
use crate::livecell::fly::http::status;
use crate::session::Session;
use axum::http::StatusCode;
use axum::response::Response;
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_livecell::sdui::Code;
use kxed_livecell::Viewer;
use kxed_livecell::{
    elements::{HtmlButton, HtmlDetails, HtmlDiv, HtmlLi, HtmlP, HtmlSummary, HtmlUl, ToHtml},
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
        let secret_block = Code::block(display.secret.clone())
            .copyable()
            .copy_label(words.t_or("fly-totp-copy-secret", "复制密钥", "Copy secret"))
            .render();
        let uri_details = HtmlDetails::new()
            .class("kxed-totp-uri-details")
            .child(
                HtmlSummary::new()
                    .class("kxed-account-note")
                    .child(Html::text(&words.t_or(
                        "fly-totp-uri-details",
                        "查看 otpauth:// 配置链接",
                        "Show otpauth:// setup URI",
                    ))),
            )
            .child(
                Code::block(display.uri.clone())
                    .copyable()
                    .copy_label(words.t_or("sdui-copy", "复制", "Copy"))
                    .render(),
            )
            .to_html();
        page = page.child(text("fly-account-totp-instructions"));
        if let Some(svg) = qr::render_svg(&display.uri, &words.t("fly-account-totp-enable")) {
            page = page.child(HtmlDiv::new().class("kxed-totp-qr").child(svg).to_html());
        }
        page = page
            .child(secret_block)
            .child(uri_details)
            .child(text("fly-account-recovery-codes"))
            .child(codes);
        if !display.recovery_codes.is_empty() {
            let joined_codes = display.recovery_codes.join("\n");
            let copy_recovery = HtmlDiv::new()
                .class("kxed-actions")
                .child(
                    HtmlButton::new()
                        .r#type("button")
                        .class("kxed-button kxed-button-outlined")
                        .attr("data-kxed-size", "sm")
                        .data("livecell-copy", joined_codes)
                        .child(Html::text(&words.t_or(
                            "fly-totp-copy-recovery",
                            "复制全部恢复码",
                            "Copy all recovery codes",
                        ))),
                )
                .to_html();
            page = page.child(copy_recovery);
        }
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

#[cfg(test)]
mod tests {
    use super::{enrollment_page, PendingTotpDisplay};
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
    fn totp_enrollment_renders_copyable_secret_folded_uri_and_copy_all_recovery_codes() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let display = PendingTotpDisplay {
            subject: "u-1".to_owned(),
            secret: "JBSWY3DPEHPK3PXP".to_owned(),
            uri: "otpauth://totp/Kxed:alice?secret=JBSWY3DPEHPK3PXP&issuer=Kxed".to_owned(),
            recovery_codes: vec!["AAAA-1111".to_owned(), "BBBB-2222".to_owned()],
        };

        let zh = Words::chinese();
        let zh_html = zh.render_account_page(
            enrollment_page(&accounts, &zh, Some(&display), None, None),
            "csrf-tok",
        );
        assert!(zh_html.contains("kxed-code-block"), "{zh_html}");
        assert!(
            zh_html.contains(r#"data-livecell-copy="JBSWY3DPEHPK3PXP""#),
            "{zh_html}"
        );
        assert!(zh_html.contains("<details class=\"kxed-totp-uri-details\">"), "{zh_html}");
        assert!(
            zh_html.contains(
                r#"data-livecell-copy="otpauth://totp/Kxed:alice?secret=JBSWY3DPEHPK3PXP&amp;issuer=Kxed""#
            ),
            "{zh_html}"
        );
        assert!(
            zh_html.contains("data-livecell-copy=\"AAAA-1111\nBBBB-2222\""),
            "{zh_html}"
        );
        assert!(zh_html.contains("复制全部恢复码"), "{zh_html}");

        let en = Words::english();
        let en_html = en.render_account_page(
            enrollment_page(&accounts, &en, Some(&display), None, None),
            "csrf-tok",
        );
        assert!(en_html.contains("Copy secret"), "{en_html}");
        assert!(en_html.contains("Copy all recovery codes"), "{en_html}");
    }
}
