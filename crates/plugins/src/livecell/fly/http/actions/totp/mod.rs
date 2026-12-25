pub(in crate::livecell::fly::http) mod render;
mod session;

use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{Failure, FlyAccounts, Words, forms, pages, redirect};
use crate::livecell::fly::http::profile::recovery::store_recovery_codes_flash;
use crate::livecell::fly::http::status;
use crate::session::Session;
use kxed_core::audit::{Actor, within_actor};
use kxed_core::http::StatusCode;
use kxed_core::http::response::Response;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::AccountError;
use render::enrollment_page;
use serde::{Deserialize, Serialize};
use session::confirm_and_refresh;
pub(in crate::livecell::fly::http) use session::{refresh_current_session, revoke, signed_out};

/// 强制 TOTP 展示态在会话中的复用窗口（略短于数据库 600 秒，避免把临近过期的二维码再展示给用户）。
pub(in crate::livecell::fly::http) const PENDING_TOTP_DISPLAY_TTL_SECS: i64 = 540;

/// 保存在当前会话里的待确认 TOTP 登记展示态：输错一次性验证码后仍完整保留二维码、密钥与恢复码。
#[derive(Clone, Serialize, Deserialize)]
pub(in crate::livecell::fly::http) struct PendingTotpDisplay {
    pub subject: String,
    pub secret: String,
    pub uri: String,
    pub recovery_codes: Vec<String>,
    #[serde(default)]
    pub expires_at: i64,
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
                        .await;
                }
            };
            let now = crate::livecell::fly::sso_stateless::now_unix().unwrap_or(0);
            let display = PendingTotpDisplay {
                subject: viewer.subject().unwrap_or_default().to_owned(),
                secret: enrollment.secret,
                uri: enrollment.uri,
                recovery_codes: enrollment.recovery_codes,
                expires_at: now.saturating_add(PENDING_TOTP_DISPLAY_TTL_SECS),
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

pub(in crate::livecell::fly::http) async fn load_pending_display(
    session: &Session,
    viewer: &Viewer,
) -> Option<PendingTotpDisplay> {
    let subject = viewer.subject()?;
    let display = session
        .get::<PendingTotpDisplay>(super::session::PENDING_TOTP_KEY)
        .await
        .ok()??;
    (display.subject == subject).then_some(display)
}
