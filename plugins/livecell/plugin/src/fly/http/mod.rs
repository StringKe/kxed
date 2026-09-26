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
        .layer(axum::middleware::map_response_with_state(
            accounts.clone(),
            recover,
        ))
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
        let mut response = self.page(None);
        response.extensions_mut().insert(Failed(self.0));
        response
    }
}

impl Failure {
    fn page(&self, recovery: Option<(String, &'static str)>) -> Response {
        use kxed_livecell::elements::{HtmlA, HtmlP, ToHtml};
        let mut page =
            kxed_livecell_fly::account::AccountPage::new("Request could not be completed")
                .class("kxed-fly")
                .style(kxed_livecell_fly::ADMIN_STYLE)
                .error(self.0.to_string());
        page = match recovery {
            Some((href, label)) => page.child(
                HtmlP::new()
                    .child(
                        HtmlA::new()
                            .href(href)
                            .child(kxed_livecell::Html::text(label)),
                    )
                    .to_html(),
            ),
            None => page.child(kxed_livecell::Html::text(
                "Return to the previous page and try again.",
            )),
        };
        protected((self.status(), axum::response::Html(page.document(""))).into_response())
    }
}

/// Failure 在 handler 里没有账户路由前缀可用：先标记，再由路由层按错误种类补上恢复入口。
#[derive(Clone, Copy)]
struct Failed(AccountError);

async fn recover(State(accounts): State<Arc<FlyAccounts>>, response: Response) -> Response {
    let Some(Failed(error)) = response.extensions().get::<Failed>().copied() else {
        return response;
    };
    // 会话失效、CSRF 丢失与挑战过期都只能重新登录；其余错误回到账户页重试，
    // 账户页在未登录时会再转到登录页。
    let recovery = match error {
        AccountError::InvalidCredentials | AccountError::Denied => {
            (accounts.path("login"), "Sign in again")
        }
        _ => (accounts.path("profile"), "Return to your account"),
    };
    Failure(error).page(Some(recovery))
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
