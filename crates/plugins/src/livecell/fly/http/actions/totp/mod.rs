mod render;

use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, redirect, Failure, FlyAccounts, Words};
use crate::auth::RevokeScope;
use crate::livecell::fly::http::profile::recovery::store_recovery_codes_flash;
use crate::livecell::fly::http::status;
use crate::session::Session;
use axum::http::StatusCode;
use axum::response::Response;
use kxed_core::audit::{within_actor, Actor};
use kxed_livecell::fly::account::{account_id, AccountError, AccountPrincipal};
use kxed_livecell::Viewer;
use render::enrollment_page;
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
            Ok(pages::render_workspace_page_with_csrf(
                accounts,
                words,
                viewer,
                None,
                &words.t("fly-account-totp-enable"),
                status::AccountSection::Profile,
                crate::livecell::fly::AccountPageKind::TotpEnroll,
                page,
                &csrf,
                &[],
                None,
            )
            .await)
        }
        "totp-confirm" => {
            let display = load_pending_display(session, viewer).await;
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
                    let page =
                        enrollment_page(accounts, words, display.as_ref(), None, Some(error));
                    let csrf = forms::csrf(session).await?;
                    let mut response = pages::render_workspace_page_with_csrf(
                        accounts,
                        words,
                        viewer,
                        None,
                        &words.t("fly-account-totp-enable"),
                        status::AccountSection::Profile,
                        crate::livecell::fly::AccountPageKind::TotpEnroll,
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
                    let page =
                        enrollment_page(accounts, words, display.as_ref(), Some(issue), None);
                    let csrf = forms::csrf(session).await?;
                    let mut response = pages::render_workspace_page_with_csrf(
                        accounts,
                        words,
                        viewer,
                        None,
                        &words.t("fly-account-totp-enable"),
                        status::AccountSection::Profile,
                        crate::livecell::fly::AccountPageKind::TotpEnroll,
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
            let codes = display.map(|d| d.recovery_codes).unwrap_or_default();
            confirm_and_refresh(accounts, session, viewer, codes).await
        }
        "totp/recovery-codes" => {
            let result = match fields.field(&fields.code, "totp-recovery-codes", "code", limit) {
                Ok(code) => accounts
                    .service()?
                    .regenerate_recovery_codes(viewer, code)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            let codes = match result {
                Ok(codes) => codes,
                Err(feedback) => {
                    return pages::profile_response(accounts, words, session, Some(feedback), None)
                        .await;
                }
            };
            let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
            if let Ok(installed) = accounts.installed() {
                let auth = &installed.auth;
                let actor =
                    Actor::new(auth.guard().as_str(), subject).unwrap_or_else(|_| Actor::system());
                within_actor(actor, async {
                    auth.record_recovery_codes_regenerated(subject);
                })
                .await;
                tracing::info!(
                    target: "kxed::livecell::admin",
                    guard = %auth.guard(),
                    subject,
                    operation = "totp_recovery_codes_regenerated",
                    "Fly TOTP recovery codes regenerated"
                );
            }
            store_recovery_codes_flash(session, subject, codes).await?;
            session
                .insert(
                    super::session::NOTICE_KEY,
                    "fly-account-recovery-codes-regenerated",
                )
                .await?;
            session.save().await?;
            Ok(redirect(&accounts.path("profile")))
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
    let now = crate::livecell::fly::sso_stateless::now_unix().unwrap_or(i64::MAX);
    accounts.notify_sso_user_revoked(subject, now);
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

/// 确认启用 TOTP 后撤销所有旧会话并用新安全戳原地续签当前浏览器会话，使 303 跳转回 `/account/profile` 后立即可一次性展示恢复码；
/// 若服务未提供新安全戳或会话存储临时故障，则退回清退并跳转登录页，保证已提交的 TOTP 启用不丢失。
async fn confirm_and_refresh(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    recovery_codes: Vec<String>,
) -> Result<Response, Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
    let Some(principal) = resolve_fresh_principal(accounts, viewer, subject).await else {
        return revoke(
            accounts,
            session,
            viewer,
            "fly-account-totp-enabled-relogin",
        )
        .await;
    };
    let auth = &accounts.installed()?.auth;
    let current_meta = match viewer.auth_session() {
        Some(id) => auth.session(id).await.ok().flatten(),
        None => None,
    };
    let remember = current_meta.as_ref().is_some_and(|info| info.remember);
    let ip = current_meta.as_ref().and_then(|info| info.ip);
    let user_agent = current_meta
        .as_ref()
        .and_then(|info| info.user_agent.clone());
    let tenant = viewer.tenant().map(str::to_owned);
    if let Err(error) = auth.revoke(subject, RevokeScope::All).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly TOTP enabled but revoking previous sessions failed");
    }
    if let Err(error) = accounts
        .establish(session, principal, remember, ip, user_agent)
        .await
    {
        tracing::warn!(target: "kxed::livecell", %error, "Fly TOTP enabled but refreshing current session failed");
        return revoke(
            accounts,
            session,
            viewer,
            "fly-account-totp-enabled-relogin",
        )
        .await;
    }
    if let Some(tenant) = tenant {
        let _ = auth.change_session_tenant(session, Some(tenant)).await;
    }
    store_recovery_codes_flash(session, subject, recovery_codes).await?;
    session
        .insert(super::session::NOTICE_KEY, "fly-account-totp-enabled")
        .await?;
    session.save().await?;
    let sso_cookie = accounts.issue_stateless_cookie(session).await;
    Ok(super::attach_cookie(
        redirect(&accounts.path("profile")),
        sso_cookie,
    ))
}

async fn resolve_fresh_principal(
    accounts: &FlyAccounts,
    viewer: &Viewer,
    subject: &str,
) -> Option<AccountPrincipal> {
    let service = accounts.service().ok()?;
    if let Ok(Some(principal)) = service.current_principal(viewer).await {
        return Some(principal);
    }
    let admin = service.admin_ref()?;
    let user_id = account_id(subject)?;
    let security_stamp = admin.find_security_stamp(user_id).await.ok()??;
    Some(AccountPrincipal {
        subject: subject.to_owned(),
        security_stamp,
    })
}
