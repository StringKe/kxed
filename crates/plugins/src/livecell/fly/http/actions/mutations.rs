use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{attach_cookie, forms, pages, redirect, session, Failure, FlyAccounts, Words};
use crate::livecell::fly::sso_stateless::hub_logout::HubLogout;
use crate::session::Session;
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Response};
use kxed_core::RequestScheme;
use kxed_livecell::fly::account::AccountError;
use std::sync::Arc;

pub(in crate::livecell::fly::http) async fn account_action(
    accounts: Arc<FlyAccounts>,
    words: Words,
    session: Session,
    (headers, scheme): (HeaderMap, Option<RequestScheme>),
    fields: forms::Fields,
    action: &'static str,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    if action == "logout" {
        let viewer = accounts
            .current_with_headers(&session, &headers)
            .await
            .ok()
            .flatten();
        session.remove_value(session::PENDING_KEY).await?;
        accounts.installed()?.auth.logout(&session).await?;
        if let Some(subject) = viewer.as_ref().and_then(kxed_livecell::Viewer::subject) {
            if let Some(sid) = viewer
                .as_ref()
                .and_then(kxed_livecell::Viewer::auth_session)
            {
                accounts.notify_sso_session_revoked(subject, sid);
            }
        }
        let installed = accounts.installed()?;
        let hub = match installed.stateless_sso.as_ref() {
            Some(rt) if !rt.is_hub() => rt.end_hub_session(&headers).await,
            _ => HubLogout::NoTicket,
        };
        let clear = accounts.clear_stateless_cookie(viewer.as_ref());
        let response = if hub == HubLogout::NotEnded {
            let hub_url = installed.sso.resolve_login_url(&headers, scheme);
            hub_session_still_active(&words, hub_url)
        } else {
            super::totp::signed_out(&accounts, &session, "fly-account-signed-out-by-you").await?
        };
        return Ok(attach_cookie(response, clear));
    }
    let viewer = super::super::authenticated(&accounts, &session).await?;
    let limit = accounts.installed()?.config.max_credential_bytes;
    let result: Result<(), Feedback> = match action {
        "profile" => match fields.field(&fields.display_name, "profile", "display_name", limit) {
            Ok(name) => accounts
                .service()?
                .update_profile(&viewer, name)
                .await
                .map_err(Feedback::Account),
            Err(issue) => Err(Feedback::Field(issue)),
        },
        "password" => match password_fields(&fields, limit) {
            Ok((current, password)) => accounts
                .service()?
                .change_password(&viewer, current, password)
                .await
                .map_err(Feedback::Account),
            Err(issue) => Err(Feedback::Field(issue)),
        },
        "tenant" if accounts.tenancy().is_single() => Err(Feedback::Account(AccountError::Denied)),
        "tenant" => match fields.required(&fields.tenant, 256) {
            Ok(tenant) if !matches!(tenant, "." | "..") => {
                match accounts.service()?.select_tenant(&viewer, tenant).await {
                    Ok(()) => {
                        accounts
                            .installed()?
                            .auth
                            .change_session_tenant(&session, Some(tenant.to_string()))
                            .await?;
                        let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                        return Ok(attach_cookie(
                            redirect(&accounts.home(Some(tenant))),
                            sso_cookie,
                        ));
                    }
                    Err(error) => Err(Feedback::Account(error)),
                }
            }
            // 空、超长与 `.`、`..` 都不是可进入的租户，与不是成员同一结论，不冒充凭据错误。
            _ => Err(Feedback::Account(AccountError::NotMember)),
        },
        "totp-start" | "totp-confirm" | "totp-disable" | "totp/recovery-codes" => {
            return super::totp::action(
                &accounts, &words, &session, &viewer, &fields, action, limit,
            )
            .await;
        }
        _ => Err(Feedback::Account(AccountError::Denied)),
    };
    if let Err(feedback) = result {
        return pages::profile_response(
            &accounts,
            &words,
            &session,
            Some(feedback),
            fields.display_name.as_deref(),
        )
        .await;
    }
    if action == "password" {
        if let Some(user_id) = viewer
            .subject()
            .and_then(kxed_livecell::fly::account::account_id)
        {
            accounts
                .emit_lifecycle(
                    kxed_livecell::fly::account::AccountLifecycleEvent::PasswordChanged { user_id },
                )
                .await;
        }
        return super::totp::revoke(&accounts, &session, &viewer, "fly-account-password-changed")
            .await;
    }
    // 存文案 key：下一次打开账户页时才按那次请求的语言解析。
    session
        .insert(session::NOTICE_KEY, "fly-account-profile-saved")
        .await?;
    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
    Ok(attach_cookie(
        redirect(&accounts.path("profile")),
        sso_cookie,
    ))
}

/// 本应用已退出，但 Hub 会话没结束：跳回本应用登录页会被 Hub 静默签回，所以明说并给出去 Hub 退出的入口。
fn hub_session_still_active(words: &Words, hub_url: Option<String>) -> Response {
    use super::super::status;
    let block = status::failure(
        words,
        words.t("fly-account-hub-session-still-active"),
        kxed_livecell::sdui::ResultStatus::Warning,
        hub_url.map(|url| (url, "fly-account-go-to-hub")),
    );
    let page = status::with(status::blank(words, "fly-account-sign-out"), block);
    super::super::protected(Html(words.render_account_page(page, "")).into_response())
}

fn password_fields(fields: &forms::Fields, limit: usize) -> Result<(&str, &str), FieldIssue> {
    let current = fields.field(
        &fields.current_password,
        "password",
        "current_password",
        limit,
    )?;
    let password = fields.field(&fields.password, "password", "password", limit)?;
    if fields.password_confirmation.as_deref() != Some(password) {
        return Err(FieldIssue::new(
            "password",
            "password_confirmation",
            "fly-account-password-mismatch",
        ));
    }
    Ok((current, password))
}
