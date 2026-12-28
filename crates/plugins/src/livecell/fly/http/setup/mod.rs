//! 独立账号合规引导流程：首次登录强制改密（`/password/setup`）与强制两步验证绑定（`/totp/setup`）。
//! 两页均采用单表单居中卡片，不进入个人资料工作区，完成后原地续签会话并自动进入原目标页面。

mod password;
mod totp;

pub(super) use password::{page as password_page, submit as password_submit};
pub(super) use totp::{page as totp_page, submit as totp_submit};

use super::actions::landing::resolve_sso_next;
use super::actions::{attach_cookie, post_login_redirect, redirect_to};
use super::words::Words;
use super::{Failure, session};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use kxed_core::RequestScheme;
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderMap, HeaderValue};
use serde::Deserialize;

#[derive(Default, Deserialize)]
pub(super) struct SetupQuery {
    pub(super) return_to: Option<String>,
    pub(super) next: Option<String>,
}

/// 校验合规完成后的回跳目标，防开放跳转：SSO 启用时先按 SSO 白名单/同站规则解析，
/// 没有结果再交给 `FlyAccounts::return_path`（站内路径，或 SSO 校验放行的跨站地址）。
pub(in crate::livecell::fly::http) fn validate_target(
    accounts: &FlyAccounts,
    headers: &HeaderMap,
    raw: &str,
) -> Option<String> {
    if let Some(sso_target) = resolve_sso_next(accounts, raw, headers) {
        return Some(sso_target);
    }
    accounts.return_path(raw)
}

pub(in crate::livecell::fly::http) fn resolve_explicit_target(
    accounts: &FlyAccounts,
    headers: &HeaderMap,
    next: Option<&str>,
    return_to: Option<&str>,
) -> Option<String> {
    next.and_then(|raw| validate_target(accounts, headers, raw))
        .or_else(|| return_to.and_then(|raw| validate_target(accounts, headers, raw)))
}

pub(in crate::livecell::fly::http) async fn store_compliance_next(
    accounts: &FlyAccounts,
    session: &Session,
    headers: &HeaderMap,
    raw: Option<&str>,
) -> Result<Option<String>, Failure> {
    let Some(valid) = raw.and_then(|value| validate_target(accounts, headers, value)) else {
        return Ok(None);
    };
    session
        .insert(session::COMPLIANCE_NEXT_KEY, valid.clone())
        .await?;
    session.save().await?;
    Ok(Some(valid))
}

pub(super) async fn resolve_and_sync_target(
    accounts: &FlyAccounts,
    session: &Session,
    headers: &HeaderMap,
    next: Option<&str>,
    return_to: Option<&str>,
) -> Result<Option<String>, Failure> {
    if let Some(explicit) = resolve_explicit_target(accounts, headers, next, return_to) {
        session
            .insert(session::COMPLIANCE_NEXT_KEY, explicit.clone())
            .await?;
        session.save().await?;
        return Ok(Some(explicit));
    }
    let stored = session.get::<String>(session::COMPLIANCE_NEXT_KEY).await?;
    Ok(stored
        .as_deref()
        .and_then(|raw| validate_target(accounts, headers, raw)))
}

pub(super) async fn finish_redirect(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &kxed_livecell::Viewer,
    request_meta: (&HeaderMap, Option<RequestScheme>),
    words: &Words,
    target: Option<String>,
    sso_cookie: Option<HeaderValue>,
) -> Result<Response, Failure> {
    let (headers, scheme) = request_meta;
    let _ = session.remove_value(session::COMPLIANCE_NEXT_KEY).await;
    let _ = session.save().await;
    let destination = target.unwrap_or_else(|| accounts.home(viewer.tenant()));
    let response = post_login_redirect(&destination, headers, scheme, words);
    Ok(attach_cookie(response, sso_cookie))
}

pub(super) fn continue_to_compliance(
    required_path: &str,
    sso_cookie: Option<HeaderValue>,
) -> Response {
    attach_cookie(redirect_to(required_path), sso_cookie)
}
