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
    let result = match action {
        "profile" => match fields.required(&fields.display_name, limit) {
            Ok(name) => accounts
                .service
                .update_profile(&viewer, name)
                .await
                .map_err(Failure),
            Err(error) => Err(error),
        },
        "password" => {
            let current = fields.required(&fields.current_password, limit);
            let password = fields.required(&fields.password, limit);
            match (current, password) {
                (Ok(current), Ok(password))
                    if fields.password_confirmation.as_deref() == Some(password) =>
                {
                    accounts
                        .service
                        .change_password(&viewer, current, password)
                        .await
                        .map_err(Failure)
                }
                _ => Err(Failure(AccountError::InvalidCredentials)),
            }
        }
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
                    Err(error) => Err(Failure(error)),
                }
            }
            Ok(_) => Err(Failure(AccountError::Denied)),
            Err(error) => Err(error),
        },
        "totp-start" | "totp-confirm" | "totp-disable" => {
            return super::totp::action(&accounts, &session, &viewer, &fields, action, limit).await;
        }
        _ => Err(Failure(AccountError::Denied)),
    };
    if let Err(Failure(error)) = result {
        return pages::profile_response(
            &accounts,
            &session,
            Some(error),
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
