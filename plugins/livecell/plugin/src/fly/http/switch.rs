//! 租户切换确认页，Panel 顶栏的租户切换器链到这里：Livecell 页面拿不到账户表单的 CSRF 令牌，
//! GET 只给确认表单，切换仍由 POST `{base}/tenant` 重新验证成员关系、变更可信身份并轮换 session。

use super::words::Words;
use super::{pages, protected, status, Failure};
use crate::fly::FlyAccounts;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use kxed_livecell::elements::{HtmlA, ToHtml};
use kxed_livecell::{Html as Content, MessageArg};
use kxed_livecell_fly::account::{AccountError, AccountForm};
use kxed_plugin_session::Session;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct Choice {
    tenant: Option<String>,
}

/// 不是成员或没给租户是 404 `NotMember`，与 POST 同一结论；所选就是当前租户时直接回到该租户的后台。
pub(super) async fn confirm(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(choice): Query<Choice>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(redirect(&accounts.path("login")));
    };
    let tenants = accounts.service()?.tenants(&viewer).await?;
    let chosen = choice
        .tenant
        .and_then(|id| tenants.into_iter().find(|tenant| tenant.id == id));
    let Some(tenant) = chosen else {
        return Err(Failure(AccountError::NotMember));
    };
    if viewer.tenant() == Some(tenant.id.as_str()) {
        return Ok(redirect(&accounts.home(Some(&tenant.id))));
    }
    let name = [("tenant", MessageArg::from(tenant.name.clone()))];
    let switch = AccountForm::new(
        accounts.path("tenant"),
        words.t_with("fly-account-switch-tenant", &name),
    )
    .primary()
    .hidden("tenant", tenant.id);
    let back = HtmlA::new()
        .href(accounts.home(viewer.tenant()))
        .child(Content::text(&words.t("fly-account-back-to-panel")));
    let page = status::page(&words, "fly-account-switch-tenant-title", None)
        .form(switch)
        .child(back.to_html());
    pages::render(page, &session).await
}

fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}
