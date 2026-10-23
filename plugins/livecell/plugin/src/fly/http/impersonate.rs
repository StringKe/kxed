//! 用户管理页的「以此用户身份」与页头横幅的「退出模拟」：Livecell 页面拿不到账户表单的 CSRF 令牌，
//! GET 只给确认表单，POST 才经 `AuthSessions::impersonate` 与 `stop_impersonating` 换 cookie 上的登录。

use super::words::Words;
use super::{forms, pages, protected, status, Failure};
use crate::fly::FlyAccounts;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::elements::{HtmlP, ToHtml};
use kxed_livecell::{Html as Content, MessageArg, Viewer};
use kxed_livecell_fly::account::{AccountError, AccountForm};
use kxed_plugin_auth::{AuthError, AuthPrincipal};
use kxed_plugin_session::Session;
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
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(pages::sign_in_again(&accounts, target.return_to.as_deref()));
    };
    let id = target_id(target.user.as_deref())?;
    if let Some(denied) = refusal(&accounts, &ctx, &viewer, id).await {
        return Ok(denied);
    }
    target_principal(&ctx, id).await?;
    let found = match accounts.admin() {
        Ok(admin) => admin.find_by_id(id).await,
        Err(error) => Err(error),
    };
    let username = match found {
        Ok(Some(account)) => account.username,
        Ok(None) => return Err(Failure(AccountError::NotFound)),
        Err(error) => return Ok(refused(error)),
    };
    let name = [("user", MessageArg::from(username))];
    let form = AccountForm::new(
        accounts.path(ACTION),
        words.t_with("fly-account-impersonate", &name),
    )
    .primary()
    .hidden("user", id.to_string());
    let hint = words.t_with("fly-account-impersonate-hint", &name);
    let back = pages::back_link(&accounts, &words, &viewer, target.return_to.as_deref());
    let page = status::page(&words, "fly-account-impersonate-title", None)
        .child(HtmlP::new().child(Content::text(&hint)).to_html())
        .form(form)
        .child(back);
    pages::render(page, &session).await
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
    if let Some(denied) = refusal(&accounts, &ctx, &viewer, id).await {
        return Ok(denied);
    }
    let principal = target_principal(&ctx, id).await?;
    let auth = &accounts.installed()?.auth;
    match auth.impersonate(&ctx, &session, principal).await {
        Ok(_) => Ok(redirect(&accounts.home(None))),
        Err(error) => Ok(refused(error)),
    }
}

/// 退出模拟的确认页；不在模拟时直接回到后台。
pub(super) async fn confirm_stop(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(pages::sign_in_again(&accounts, target.return_to.as_deref()));
    };
    if viewer.impersonator().is_none() {
        return Ok(redirect(&accounts.home(viewer.tenant())));
    }
    let form = AccountForm::new(
        accounts.path("stop-impersonating"),
        words.t("fly-account-stop-impersonating"),
    )
    .primary();
    let back = pages::back_link(&accounts, &words, &viewer, target.return_to.as_deref());
    let page = status::page(&words, "fly-account-stop-impersonating-title", None)
        .form(form)
        .child(back);
    pages::render(page, &session).await
}

/// 换回操作者原来所在的租户；操作者在模拟期间被停用或改密时这次登录结束，要重新登录。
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
        Ok(info) => Ok(redirect(&accounts.home(info.tenant.as_deref()))),
        Err(AuthError::Invalid) => Ok(redirect(&accounts.home(None))),
        Err(error) => Err(error.into()),
    }
}

/// 账户 id 的写法是公开的，写错不透露账户在不在；没有 Fly SeaORM 账户表的宿主读不到目标的安全戳，不给这个动作。
fn target_id(user: Option<&str>) -> Result<i64, Failure> {
    if !cfg!(feature = "fly-seaorm") {
        return Err(Failure(AccountError::Denied));
    }
    user.and_then(kxed_livecell_fly::account::account_id)
        .ok_or(Failure(AccountError::NotFound))
}

/// Policy 只凭账户 id 判定，放行之后才读账户表：无权的人无论 id 存在与否都得到同一个 403，不能按 404 枚举账户。
/// `None` 是放行。
async fn refusal(
    accounts: &FlyAccounts,
    ctx: &AppCtx,
    viewer: &Viewer,
    id: i64,
) -> Option<Response> {
    let guard = match accounts.installed() {
        Ok(installed) => installed.auth.guard().clone(),
        Err(error) => return Some(Failure(error).into_response()),
    };
    let principal = AuthPrincipal::new(id.to_string());
    let decided = async {
        let identity = ctx.require_identity_of(&guard).await?;
        ctx.can_as(&identity, ACTION, &principal).await
    };
    match decided.await {
        Ok(true) if viewer.impersonator().is_none() => None,
        Ok(_) => Some(Failure(AccountError::Denied).into_response()),
        Err(error) => Some(refused(error)),
    }
}

/// 目标账户当前的安全戳从 Fly 的 SeaORM 账户表读出，模拟会话随它改密或停用而失效；停用或不存在的账户是 404。
#[cfg(feature = "fly-seaorm")]
async fn target_principal(ctx: &AppCtx, id: i64) -> Result<AuthPrincipal, Failure> {
    use kxed_livecell_fly::seaorm::account::tables::user;
    use kxed_plugin_seaorm::sea_orm::{DatabaseConnection, EntityTrait};
    let database = ctx
        .state::<DatabaseConnection>()
        .ok_or(AccountError::Unavailable)?;
    let row = user::Entity::find_by_id(id)
        .one(&*database)
        .await
        .map_err(|_| AccountError::Unavailable)?;
    let row = row
        .filter(|row| !row.disabled)
        .ok_or(AccountError::NotFound)?;
    Ok(AuthPrincipal::new(id.to_string()).with_security_stamp(row.stamp))
}

#[cfg(not(feature = "fly-seaorm"))]
async fn target_principal(_ctx: &AppCtx, _id: i64) -> Result<AuthPrincipal, Failure> {
    Err(Failure(AccountError::Denied))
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
