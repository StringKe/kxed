use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, redirect, session, Failure, FlyAccounts};
use axum::response::Response;
use kxed_livecell_fly::account::AccountError;
use kxed_plugin_auth::RevokeScope;
use kxed_plugin_session::Session;
use std::sync::Arc;

pub(in crate::fly::http) async fn account_action(
    accounts: Arc<FlyAccounts>,
    session: Session,
    fields: forms::Fields,
    action: &'static str,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    if action == "logout" {
        session.remove_value(session::PENDING_KEY).await?;
        accounts.installed()?.auth.logout(&session).await?;
        return Ok(redirect(&accounts.path("login")));
    }
    let viewer = super::super::authenticated(&accounts, &session).await?;
    let limit = accounts.installed()?.config.max_credential_bytes;
    let result: Result<(), Feedback> = match action {
        "profile" => match fields.field(&fields.display_name, "profile", "display_name", limit) {
            Ok(name) => accounts
                .service
                .update_profile(&viewer, name)
                .await
                .map_err(Feedback::Account),
            Err(issue) => Err(Feedback::Field(issue)),
        },
        "password" => match password_fields(&fields, limit) {
            Ok((current, password)) => accounts
                .service
                .change_password(&viewer, current, password)
                .await
                .map_err(Feedback::Account),
            Err(issue) => Err(Feedback::Field(issue)),
        },
        "tenant" => match fields.required(&fields.tenant, 256) {
            Ok(tenant) if !matches!(tenant, "." | "..") => {
                match accounts.service.select_tenant(&viewer, tenant).await {
                    Ok(()) => {
                        accounts
                            .installed()?
                            .auth
                            .change_session_tenant(&session, Some(tenant.to_string()))
                            .await?;
                        return Ok(redirect(&accounts.home(Some(tenant))));
                    }
                    Err(error) => Err(Feedback::Account(error)),
                }
            }
            Ok(_) => Err(Feedback::Account(AccountError::Denied)),
            Err(Failure(error)) => Err(Feedback::Account(error)),
        },
        "totp-start" | "totp-confirm" | "totp-disable" => {
            return super::totp::action(&accounts, &session, &viewer, &fields, action, limit).await;
        }
        _ => Err(Feedback::Account(AccountError::Denied)),
    };
    if let Err(feedback) = result {
        return pages::profile_response(
            &accounts,
            &session,
            Some(feedback),
            fields.display_name.as_deref(),
        )
        .await;
    }
    if action == "password" {
        accounts
            .installed()?
            .auth
            .revoke(
                viewer.subject().ok_or(Failure(AccountError::Denied))?,
                RevokeScope::All,
            )
            .await?;
        accounts.installed()?.auth.logout(&session).await?;
        return Ok(redirect(&accounts.path("login")));
    }
    session.insert(session::NOTICE_KEY, "Profile saved").await?;
    Ok(redirect(&accounts.path("profile")))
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
            "The passwords do not match",
        ));
    }
    Ok((current, password))
}
