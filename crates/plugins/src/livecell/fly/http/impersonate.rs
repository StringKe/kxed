//! 用户管理页的「以此用户身份」与页头横幅的「退出模拟」：Livecell 页面拿不到账户表单的 CSRF 令牌，GET 只给确认表单，POST 才经 `AuthSessions::impersonate` 与 `stop_impersonating` 换 cookie 上的登录。

use super::words::Words;
use super::{forms, pages, protected, status, Failure};
use crate::auth::{AuthError, AuthPrincipal};
use crate::livecell::fly::{account_error_of, FlyAccounts};
use crate::session::Session;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountError, AccountForm};
use kxed_livecell::{MessageArg, Viewer};
use serde::Deserialize;
use std::sync::Arc;

/// 应用的 `Policy<AuthPrincipal>` 按这个动作名放行。
const ACTION: &str = "impersonate";

#[derive(Deserialize)]
pub(super) struct Target {
    user: Option<String>,
    return_to: Option<String>,
}

/// 确认页只给有权模拟的人看到目标的用户名；无权是 403，与提交时同一个 Policy 结论。
pub(super) async fn confirm(
    State(accounts): State<Arc<FlyAccounts>>,
    ctx: AppCtx,
    words: Words,
    session: Session,
    headers: axum::http::HeaderMap,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(pages::sign_in_again(
            &accounts,
            target.return_to.as_deref(),
            &headers,
        ));
    };
    let id = target_id(target.user.as_deref())?;
    if let Err(error) = admitted(&accounts, &ctx, &viewer, id).await {
        return Ok(refused(error));
    }
    let found = match accounts.admin() {
        Ok(admin) => admin.find_by_id(id).await,
        Err(error) => Err(error),
    };
    let username = match found {
        Ok(Some(account)) => account.identifier,
        Ok(None) => return Err(Failure(AccountError::NotFound)),
        Err(error) => return Ok(refused(error)),
    };
    let name = [("user", MessageArg::from(username))];
    let form = AccountForm::new(
        accounts.path(ACTION),
        words.t_with("fly-account-impersonate", &name),
    )
    .primary()
    .main_form()
    .hidden("user", id.to_string());
    let hint = words.t_with("fly-account-impersonate-hint", &name);
    let back = operator_back_link(&accounts, &words, target.return_to.as_deref());
    let page = status::page(&words, "fly-account-impersonate-title", None)
        .child(status::RenderedFragment::render(|sink| {
            sink.buf.push_static(r#"<p class="kxed-account-note">"#);
            sink.buf.push_escaped(&hint);
            sink.buf.push_static("</p>");
        }))
        .form(form)
        .child(back);
    let csrf = forms::csrf(&session).await?;
    Ok(pages::render_customized(
        &accounts,
        &words,
        crate::livecell::fly::AccountPageKind::Impersonate,
        Some(viewer),
        &csrf,
        target.return_to.as_deref(),
        page,
    )
    .await)
}

pub(super) async fn submit(
    State(accounts): State<Arc<FlyAccounts>>,
    ctx: AppCtx,
    session: Session,
    forms::PostedForm(fields): forms::PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let viewer = super::authenticated(&accounts, &session).await?;
    let id = target_id(fields.user.as_deref())?;
    let principal = match admitted(&accounts, &ctx, &viewer, id).await {
        Ok(principal) => principal,
        Err(error) => return Ok(refused(error)),
    };
    let auth = &accounts.installed()?.auth;
    match auth.impersonate(&ctx, &session, principal).await {
        Ok(_) => {
            let sso_cookie = accounts.issue_stateless_cookie(&session).await;
            Ok(super::actions::attach_cookie(
                redirect(&accounts.home(None)),
                sso_cookie,
            ))
        }
        Err(error) => Ok(refused(error)),
    }
}

/// 退出模拟的确认页；不在模拟时直接回到后台。
pub(super) async fn confirm_stop(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: axum::http::HeaderMap,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(pages::sign_in_again(
            &accounts,
            target.return_to.as_deref(),
            &headers,
        ));
    };
    if viewer.impersonator().is_none() {
        return Ok(redirect(&accounts.home(None)));
    }
    let form = AccountForm::new(
        accounts.path("stop-impersonating"),
        words.t("fly-account-stop-impersonating"),
    )
    .primary()
    .main_form();
    let back = pages::back_link(&accounts, &words, &viewer, target.return_to.as_deref());
    let page = status::page(&words, "fly-account-stop-impersonating-title", None)
        .form(form)
        .child(back);
    let csrf = forms::csrf(&session).await?;
    Ok(pages::render_customized(
        &accounts,
        &words,
        crate::livecell::fly::AccountPageKind::StopImpersonating,
        Some(viewer),
        &csrf,
        target.return_to.as_deref(),
        page,
    )
    .await)
}

/// 换回操作者进入模拟前所在的租户并回到不带租户的后台首页：退出前的页面属于被模拟的账户，操作者租户的 home 也常是他无权的业务页。
/// 操作者在模拟期间被停用或改密时这次登录结束，要重新登录。
pub(super) async fn stop(
    State(accounts): State<Arc<FlyAccounts>>,
    session: Session,
    forms::PostedForm(fields): forms::PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    match accounts
        .installed()?
        .auth
        .stop_impersonating(&session)
        .await
    {
        Ok(_) => {
            let sso_cookie = accounts.issue_stateless_cookie(&session).await;
            Ok(super::actions::attach_cookie(
                redirect(&accounts.home(None)),
                sso_cookie,
            ))
        }
        Err(AuthError::Invalid) => {
            let clear = accounts.clear_stateless_cookie(None);
            Ok(super::actions::attach_cookie(
                redirect(&accounts.home(None)),
                clear,
            ))
        }
        Err(error) => Err(error.into()),
    }
}

/// 运维所在租户的 home 常常是他无权的业务页，没有 `return_to` 时回到不带租户的后台首页，与模拟成功后的落点相同。
fn operator_back_link(
    accounts: &FlyAccounts,
    words: &Words,
    return_to: Option<&str>,
) -> status::RenderedFragment {
    let href = return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(None));
    pages::link(href, &words.t("fly-account-back-to-panel"))
}

/// 账户 id 的写法是公开的，写错不透露账户在不在。
fn target_id(user: Option<&str>) -> Result<i64, Failure> {
    user.and_then(kxed_livecell::fly::account::account_id)
        .ok_or(Failure(AccountError::NotFound))
}

/// 这次判定与随后 `AuthSessions::impersonate` 里的判定拿到同一个 target：带目标当前安全戳的 `AuthPrincipal`，目标不存在或已停用时只带 id。
/// 判定先于读到的结论：无权的人无论 id 存在与否、读没读成都得到同一个 403，不能按 404 枚举账户；放行之后目标不存在是 404。
async fn admitted(
    accounts: &FlyAccounts,
    ctx: &AppCtx,
    viewer: &Viewer,
    id: i64,
) -> Result<AuthPrincipal, AppErr> {
    let installed = accounts.installed().map_err(account_error_of)?;
    let guard = installed.auth.guard().clone();
    let read = target_principal(accounts, id).await;
    let target = match &read {
        Ok(Some(found)) => found.clone(),
        _ => AuthPrincipal::new(id.to_string()),
    };
    let identity = ctx.require_identity_of(&guard).await?;
    let same_primary = ctx
        .request_context()
        .and_then(|req| req.identity())
        .is_some_and(|primary| {
            primary.guard() == identity.guard() && primary.subject() == identity.subject()
        });
    let principal_type = installed
        .principal_type
        .clone()
        .or_else(|| {
            same_primary.then(|| {
                ctx.auth()
                    .principal()
                    .filter(|p| p.id() == identity.subject())
                    .map(|p| p.entity_type().to_owned())
            })?
        })
        .unwrap_or_else(|| identity.guard().as_str().to_owned());
    let actor_uid = kxed_core::auth::PrincipalUid::new(principal_type.as_str(), identity.subject())
        .map_err(|_| account_error_of(AccountError::Denied))?;
    let target_uid =
        kxed_core::auth::EntityUid::new(principal_type.as_str(), target.subject.as_str())
            .map_err(|_| account_error_of(AccountError::Denied))?;
    let req = kxed_core::auth::AuthzRequest::new(actor_uid, "Auth::Action::\"Impersonate\"")
        .with_resource(target_uid, std::collections::BTreeMap::new())
        .with_context(kxed_core::auth::AuthContext::from_identity(&identity));
    let allowed = ctx.auth().inspect_request(&req).await?.is_allowed();
    if !allowed || viewer.impersonator().is_some() || identity.subject() == target.subject {
        return Err(account_error_of(AccountError::Denied));
    }
    read?.ok_or_else(|| account_error_of(AccountError::NotFound))
}

/// 目标账户当前的安全戳经管理面 `find_security_stamp` 读出，模拟会话随它改密或停用而失效；停用或不存在的账户是 `None`，service 没有管理面是 500。
async fn target_principal(
    accounts: &FlyAccounts,
    id: i64,
) -> Result<Option<AuthPrincipal>, AppErr> {
    let stamp = accounts.admin()?.find_security_stamp(id).await?;
    Ok(stamp.map(|stamp| AuthPrincipal::new(id.to_string()).with_security_stamp(stamp)))
}

/// 账户页的结论页只认 `AccountError`；Policy 未登记这类装配错误照原样回 `AppErr`。
fn refused(error: AppErr) -> Response {
    let account = match error.status() {
        StatusCode::FORBIDDEN => AccountError::Denied,
        StatusCode::UNAUTHORIZED => AccountError::SignedOut,
        StatusCode::NOT_FOUND => AccountError::NotFound,
        StatusCode::SERVICE_UNAVAILABLE => AccountError::Unavailable,
        _ => return error.into_response(),
    };
    Failure(account).into_response()
}

fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}
