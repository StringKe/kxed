use super::forms::FieldIssue;
use super::pages::Feedback;
use super::{forms, pages, redirect, Failure, FlyAccounts};
use crate::fly::http::status;
use axum::http::StatusCode;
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
            let result = match fields.field(
                &fields.current_password,
                "totp-start",
                "current_password",
                limit,
            ) {
                Ok(password) => accounts
                    .service
                    .begin_totp(viewer, password)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            let enrollment = match result {
                Ok(enrollment) => enrollment,
                Err(feedback) => {
                    return pages::profile_response(accounts, session, Some(feedback), None).await
                }
            };
            let page = AccountPage::new("Enable authenticator")
                .child(HtmlP::new().child(Html::text("Add this secret to your authenticator, then save the recovery codes before enabling it.")).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.secret)).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.uri)).to_html())
                .child(HtmlP::new().child(Html::text("Recovery codes")).to_html())
                .child(HtmlPre::new().child(Html::text(&enrollment.recovery_codes.join("\n"))).to_html())
                .form(confirmation_form(accounts, None));
            pages::render(page, session).await
        }
        "totp-confirm" => {
            let result = match fields.field(&fields.code, "totp-confirm", "code", limit) {
                Ok(code) => accounts
                    .service
                    .confirm_totp(viewer, code)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            match result {
                Ok(()) => {}
                Err(Feedback::Account(error)) => {
                    let page = confirmation(accounts, None, Some(error));
                    return pages::render_error(page, session, error).await;
                }
                Err(Feedback::Field(issue)) => {
                    let mut response =
                        pages::render(confirmation(accounts, Some(issue), None), session).await?;
                    *response.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
                    return Ok(response);
                }
            }
            revoke(accounts, session, viewer).await?;
            Ok(redirect(&accounts.path("login")))
        }
        "totp-disable" => {
            let result = match disable_fields(fields, limit) {
                Ok((password, code)) => accounts
                    .service
                    .disable_totp(viewer, password, code)
                    .await
                    .map_err(Feedback::Account),
                Err(issue) => Err(Feedback::Field(issue)),
            };
            if let Err(feedback) = result {
                return pages::profile_response(accounts, session, Some(feedback), None).await;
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
    issue: Option<FieldIssue>,
    error: Option<AccountError>,
) -> AccountPage {
    status::page("Enable authenticator", error).form(confirmation_form(accounts, issue))
}

fn confirmation_form(accounts: &FlyAccounts, issue: Option<FieldIssue>) -> AccountForm {
    let input = AccountInput::text("code", "Authentication code", "").autocomplete("one-time-code");
    let input = match issue {
        Some(issue) => input.error(issue.message),
        None => input,
    };
    AccountForm::new(
        accounts.path("totp-confirm"),
        "I saved my recovery codes; enable authenticator",
    )
    .primary()
    .input(input)
}
