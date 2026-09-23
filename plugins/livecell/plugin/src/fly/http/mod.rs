mod actions;
mod forms;
mod pages;

use super::{session, FlyAccounts};
use axum::{
    extract::{DefaultBodyLimit, State},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use kxed_livecell_fly::account::AccountError;
use kxed_plugin_session::Session;
use std::sync::Arc;

pub(super) fn router(accounts: Arc<FlyAccounts>, limit: usize) -> Router {
    let mut router = Router::new()
        .route(
            &accounts.path("login"),
            get(pages::login).post(actions::login),
        )
        .route(
            &accounts.path("challenge"),
            get(pages::challenge).post(actions::challenge),
        )
        .route(&accounts.path("profile"), get(pages::profile));
    for action in [
        "logout",
        "profile",
        "password",
        "tenant",
        "totp-start",
        "totp-confirm",
        "totp-disable",
    ] {
        router = router.route(
            &accounts.path(action),
            axum::routing::post(
                move |State(accounts): State<Arc<FlyAccounts>>,
                      session: Session,
                      axum::Form(fields): axum::Form<forms::Fields>| async move {
                    actions::account_action(accounts, session, fields, action).await
                },
            ),
        );
    }
    router
        .layer(DefaultBodyLimit::max(limit))
        .with_state(accounts)
}

pub(super) struct Failure(AccountError);

impl From<AccountError> for Failure {
    fn from(value: AccountError) -> Self {
        Self(value)
    }
}

impl From<kxed_plugin_auth::AuthError> for Failure {
    fn from(error: kxed_plugin_auth::AuthError) -> Self {
        Self(session::auth_error(error))
    }
}

impl From<kxed_plugin_session::tower_sessions::session::Error> for Failure {
    fn from(_: kxed_plugin_session::tower_sessions::session::Error) -> Self {
        Self(AccountError::Unavailable)
    }
}

impl Failure {
    fn status(&self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self.0 {
            AccountError::InvalidCredentials => StatusCode::UNAUTHORIZED,
            AccountError::Denied => StatusCode::FORBIDDEN,
            AccountError::Conflict => StatusCode::CONFLICT,
            AccountError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            AccountError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let page = kxed_livecell_fly::account::AccountPage::new("Request could not be completed")
            .class("kxed-fly")
            .style(kxed_livecell_fly::ADMIN_STYLE)
            .error(self.0.to_string())
            .child(kxed_livecell::Html::text(
                "Return to the previous page and try again.",
            ));
        protected((self.status(), axum::response::Html(page.document(""))).into_response())
    }
}

pub(super) fn protected(mut response: Response) -> Response {
    use axum::http::{header, HeaderValue};
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

pub(super) async fn authenticated(
    accounts: &FlyAccounts,
    session: &Session,
) -> Result<kxed_livecell::Viewer, Failure> {
    accounts
        .current(session)
        .await?
        .ok_or(Failure(AccountError::InvalidCredentials))
}
