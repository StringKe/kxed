use super::{forms, pages, redirect, Failure, FlyAccounts};
use axum::response::Response;
use kxed_livecell::Viewer;
use kxed_livecell::{
    elements::{HtmlP, HtmlPre, ToHtml},
    Html,
};
use kxed_livecell_fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_plugin_auth::RevokeScope;
use kxed_plugin_session::Session;

pub(super) async fn action(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    fields: &forms::Fields,
    action: &str,
    limit: usize,
) -> Result<Response, Failure> {
    match action {
        "totp-start" => {
            let result = match fields.required(&fields.current_password, limit) {
                Ok(password) => accounts
                    .service
                    .begin_totp(viewer, password)
                    .await
                    .map_err(Failure),
                Err(error) => Err(error),
            };
            let enrollment = match result {
                Ok(enrollment) => enrollment,
                Err(Failure(error)) => {
                    return pages::profile_response(accounts, session, Some(error.into()), None)
                        .await
                }
            };
            let page = AccountPage::new("Enable authenticator")
                .child(HtmlP::new().child(Html::text("Add this secret to your authenticator, then save the recovery codes before enabling it.")).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.secret)).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.uri)).to_html())
                .child(HtmlP::new().child(Html::text("Recovery codes")).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.recovery_codes.join("\n"))).to_html())
                .form(confirmation_form(accounts));
            pages::render(page, session).await
        }
        "totp-confirm" => {
            let result = match fields.required(&fields.code, limit) {
                Ok(code) => accounts
                    .service
                    .confirm_totp(viewer, code)
                    .await
                    .map_err(Failure),
                Err(error) => Err(error),
            };
            if let Err(Failure(error)) = result {
                return pages::render_error(confirmation(accounts, Some(error)), session, error)
                    .await;
            }
            revoke(accounts, session, viewer).await?;
            Ok(redirect(&accounts.path("login")))
        }
        "totp-disable" => {
            let result = match (
                fields.required(&fields.current_password, limit),
                fields.required(&fields.code, limit),
            ) {
                (Ok(password), Ok(code)) => accounts
                    .service
                    .disable_totp(viewer, password, code)
                    .await
                    .map_err(Failure),
                _ => Err(Failure(AccountError::InvalidCredentials)),
            };
            if let Err(Failure(error)) = result {
                return pages::profile_response(accounts, session, Some(error.into()), None).await;
            }
            revoke(accounts, session, viewer).await?;
            Ok(redirect(&accounts.path("login")))
        }
        _ => Err(Failure(AccountError::Denied)),
    }
}

async fn revoke(accounts: &FlyAccounts, session: &Session, viewer: &Viewer) -> Result<(), Failure> {
    let auth = &accounts.installed()?.auth;
    auth.revoke(
        viewer.subject().ok_or(Failure(AccountError::Denied))?,
        RevokeScope::All,
    )
    .await?;
    auth.logout(session).await?;
    Ok(())
}

fn confirmation(accounts: &FlyAccounts, error: Option<AccountError>) -> AccountPage {
    let page = AccountPage::new("Enable authenticator").form(confirmation_form(accounts));
    match error {
        Some(error) => page.error(error.to_string()),
        None => page,
    }
}

fn confirmation_form(accounts: &FlyAccounts) -> AccountForm {
    AccountForm::new(
        accounts.path("totp-confirm"),
        "I saved my recovery codes; enable authenticator",
    )
    .primary()
    .input(AccountInput::text("code", "Authentication code", "").autocomplete("one-time-code"))
}
