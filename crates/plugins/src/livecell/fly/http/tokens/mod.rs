//! 账户中心原生 HTTP 个人 API Token 管理路由：`GET {base}/tokens`、`POST {base}/tokens`（签发）与 `POST {base}/tokens/revoke`（吊销）。
//! 所有写入严格校验 session CSRF 与 Cookie 会话；一次性明文仅在签发当次 200 响应体渲染，绝不落盘、不写 session、不写入列表。

mod abilities;
mod form;
mod list;
mod render;
mod select;

use super::pages::{render_workspace_with_csrf, sign_in_again};
use super::words::Words;
use super::{Failure, authenticated_with_headers, forms, protected, rejected, session, status};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use form::{parse_issue_form, parse_revoke_form};
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::{Query, State};
use kxed_core::http::response::{IntoResponse, Redirect, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::fly::account::{
    API_TOKENS_STYLE, AccountError, ApiTokenError, ApiTokenService, IssueApiTokenRequest,
    IssuedApiToken, expiry_choices,
};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Default, Deserialize)]
pub(super) struct TokensQuery {
    return_to: Option<String>,
}

pub(super) struct FormDraft {
    pub name: String,
    pub abilities: BTreeSet<String>,
    pub expires_in_days: u32,
}

impl FormDraft {
    fn empty(accounts: &FlyAccounts) -> Self {
        let default_days = expiry_choices(accounts.max_expiry_days())
            .first()
            .copied()
            .unwrap_or(7);
        Self {
            name: String::new(),
            abilities: BTreeSet::new(),
            expires_in_days: default_days,
        }
    }
}

pub(super) struct PageView<'a> {
    pub return_to: Option<&'a str>,
    pub draft: &'a FormDraft,
    pub newly_issued: Option<&'a IssuedApiToken>,
    pub error: Option<ApiTokenError>,
    pub notice: Option<&'a str>,
}

pub(super) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: kxed_core::http::HeaderMap,
    Query(query): Query<TokensQuery>,
) -> Result<Response, Failure> {
    if let Some(target) =
        accounts.hub_account_redirect(&headers, "tokens", query.return_to.as_deref())
    {
        return Ok(Redirect::to(&target).into_response());
    }
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(Failure(AccountError::SignedOut)) => {
            return Ok(sign_in_again(
                &accounts,
                query.return_to.as_deref(),
                &headers,
            ));
        }
        Err(error) => return Err(error),
    };
    let notice = session.remove::<String>(session::NOTICE_KEY).await?;
    let draft = FormDraft::empty(&accounts);
    let view = PageView {
        return_to: query.return_to.as_deref(),
        draft: &draft,
        newly_issued: None,
        error: None,
        notice: notice.as_deref(),
    };
    render_tokens_response(&accounts, &words, &session, &viewer, view).await
}

pub(super) async fn issue(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    let form = match parse_issue_form(&headers, &body) {
        Ok(form) => form,
        Err(status) => return Ok(rejected(status)),
    };
    verify_csrf(&session, &form.csrf).await?;
    let viewer = authenticated_with_headers(&accounts, &session, &headers).await?;
    let draft = FormDraft {
        name: form.name.clone(),
        abilities: form.abilities.iter().cloned().collect(),
        expires_in_days: form.expires_in_days.unwrap_or(0),
    };
    let return_to = form.return_to.as_deref();
    if accounts.token_issuance_paused_reason().is_some() {
        let view = PageView {
            return_to,
            draft: &draft,
            newly_issued: None,
            error: Some(ApiTokenError::IssuancePaused),
            notice: None,
        };
        return render_tokens_response(&accounts, &words, &session, &viewer, view).await;
    }
    if viewer.impersonator().is_some() {
        let view = PageView {
            return_to,
            draft: &draft,
            newly_issued: None,
            error: Some(ApiTokenError::ImpersonationForbidden),
            notice: None,
        };
        return render_tokens_response(&accounts, &words, &session, &viewer, view).await;
    }
    let Some(expires_in_days) = form.expires_in_days else {
        let view = PageView {
            return_to,
            draft: &draft,
            newly_issued: None,
            error: Some(ApiTokenError::InvalidExpiry),
            notice: None,
        };
        return render_tokens_response(&accounts, &words, &session, &viewer, view).await;
    };
    let request = IssueApiTokenRequest {
        name: form.name,
        abilities: form.abilities,
        expires_in_days,
    };
    match accounts.issue(&viewer, request).await {
        Ok(issued) => {
            let cleared = FormDraft::empty(&accounts);
            let view = PageView {
                return_to,
                draft: &cleared,
                newly_issued: Some(&issued),
                error: None,
                notice: Some("fly-api-tokens-issued"),
            };
            render_tokens_response(&accounts, &words, &session, &viewer, view).await
        }
        Err(error) => {
            let view = PageView {
                return_to,
                draft: &draft,
                newly_issued: None,
                error: Some(error),
                notice: None,
            };
            render_tokens_response(&accounts, &words, &session, &viewer, view).await
        }
    }
}

pub(super) async fn revoke(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    let form = match parse_revoke_form(&headers, &body) {
        Ok(form) => form,
        Err(status) => return Ok(rejected(status)),
    };
    verify_csrf(&session, &form.csrf).await?;
    let viewer = authenticated_with_headers(&accounts, &session, &headers).await?;
    let return_to = form.return_to.as_deref();
    let outcome = if form.token_id.is_empty() {
        Err(ApiTokenError::NotFound)
    } else {
        accounts.revoke(&viewer, &form.token_id).await
    };
    match outcome {
        Ok(()) => {
            session
                .insert(session::NOTICE_KEY, "fly-api-tokens-revoked")
                .await?;
            session.save().await?;
            let target = render::tokens_url(&accounts, return_to);
            Ok(protected(Redirect::to(&target).into_response()))
        }
        Err(error) => {
            let draft = FormDraft::empty(&accounts);
            let view = PageView {
                return_to,
                draft: &draft,
                newly_issued: None,
                error: Some(error),
                notice: None,
            };
            render_tokens_response(&accounts, &words, &session, &viewer, view).await
        }
    }
}

async fn render_tokens_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: &kxed_livecell::Viewer,
    view: PageView<'_>,
) -> Result<Response, Failure> {
    let profile = accounts.resolve_account_profile(viewer).await?;
    let tokens = accounts
        .list(viewer)
        .await
        .map_err(token_to_account_error)?;
    let csrf = forms::csrf(session).await?;
    let page = render::build_page(accounts, words, viewer, &profile, &tokens, &csrf, &view);
    let impersonated_user = viewer
        .impersonator()
        .map(|_| match profile.display_name.trim() {
            "" => profile.identifier(),
            name => name,
        });
    let mut response = render_workspace_with_csrf(
        accounts,
        words,
        viewer,
        view.return_to,
        &words.t("fly-api-tokens-title"),
        status::AccountSection::Tokens,
        page,
        &csrf,
        &[API_TOKENS_STYLE],
        impersonated_user,
    )
    .await;
    if let Some(error) = view.error {
        *response.status_mut() = status_of(error);
    }
    Ok(response)
}

fn status_of(error: ApiTokenError) -> StatusCode {
    match error {
        ApiTokenError::ImpersonationForbidden
        | ApiTokenError::IssuancePaused
        | ApiTokenError::Denied => StatusCode::FORBIDDEN,
        ApiTokenError::InvalidName
        | ApiTokenError::InvalidAbilities
        | ApiTokenError::InvalidExpiry => StatusCode::UNPROCESSABLE_ENTITY,
        ApiTokenError::NotFound => StatusCode::NOT_FOUND,
        ApiTokenError::SignedOut => StatusCode::UNAUTHORIZED,
        ApiTokenError::LimitReached => StatusCode::TOO_MANY_REQUESTS,
        ApiTokenError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn token_to_account_error(error: ApiTokenError) -> Failure {
    Failure(match error {
        ApiTokenError::SignedOut => AccountError::SignedOut,
        ApiTokenError::Denied
        | ApiTokenError::ImpersonationForbidden
        | ApiTokenError::IssuancePaused => AccountError::Denied,
        ApiTokenError::NotFound => AccountError::NotFound,
        ApiTokenError::LimitReached => AccountError::RateLimited,
        _ => AccountError::Unavailable,
    })
}

async fn verify_csrf(session: &Session, csrf: &str) -> Result<(), Failure> {
    crate::session::verify_csrf(session, csrf)
        .await
        .map_err(|error| {
            Failure(match error {
                CsrfError::Rejected => AccountError::CsrfRejected,
                CsrfError::Unavailable => AccountError::Unavailable,
            })
        })
}
