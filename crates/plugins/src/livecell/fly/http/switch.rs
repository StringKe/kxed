//! 租户切换确认页，Panel 顶栏的租户切换器链到这里：Livecell 页面拿不到账户表单的 CSRF 令牌，GET 只给确认表单，切换仍由 POST `{base}/tenant` 重新验证成员关系、变更可信身份并轮换 session。

use super::words::Words;
use super::{pages, protected, status, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use kxed_livecell::elements::{HtmlP, ToHtml};
use kxed_livecell::fly::account::{AccountError, AccountForm};
use kxed_livecell::{Html as Content, MessageArg};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct Choice {
    tenant: Option<String>,
    return_to: Option<String>,
}

/// 不是成员或没给租户是 404 `NotMember`，与 POST 同一结论；所选就是当前租户时直接回到该租户的后台。
/// 只核对所选与当前两个租户的成员资格，不取全部成员租户。
pub(super) async fn confirm(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: axum::http::HeaderMap,
    Query(choice): Query<Choice>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current(&session).await? else {
        return Ok(pages::sign_in_again(
            &accounts,
            choice.return_to.as_deref(),
            &headers,
        ));
    };
    if accounts.tenancy().is_single() {
        let entered = super::actions::ensure_session_tenant(&accounts, &session, None).await?;
        let tenant = entered.as_deref().or_else(|| viewer.tenant());
        return Ok(redirect(&accounts.home(tenant)));
    }
    let service = accounts.service()?;
    let chosen = match choice.tenant.as_deref() {
        Some(id) => service.find_member_tenant(&viewer, id).await?,
        None => None,
    };
    let Some(tenant) = chosen else {
        return Err(Failure(AccountError::NotMember));
    };
    if viewer.tenant() == Some(tenant.id.as_str()) {
        return Ok(redirect(&accounts.home(Some(&tenant.id))));
    }
    let current = match viewer.tenant() {
        Some(id) => service.find_member_tenant(&viewer, id).await?,
        None => None,
    };
    let name = [("tenant", MessageArg::from(tenant.name.clone()))];
    let switch = AccountForm::new(
        accounts.path("tenant"),
        words.t_with("fly-account-switch-tenant", &name),
    )
    .primary()
    .as_main_form()
    .hidden("tenant", tenant.id);
    let mut page = status::page(&words, "fly-account-switch-tenant-title", None);
    if let Some(current) = current {
        let name = [("tenant", MessageArg::from(current.name))];
        let line = words.t_with("fly-account-current-tenant", &name);
        page = page.child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Content::text(&line))
                .to_html(),
        );
    }
    let back = pages::back_link(&accounts, &words, &viewer, choice.return_to.as_deref());
    let csrf = super::forms::csrf(&session).await?;
    Ok(pages::render_customized(
        &accounts,
        &words,
        crate::livecell::fly::AccountPageKind::TenantSwitch,
        Some(viewer),
        &csrf,
        choice.return_to.as_deref(),
        page.form(switch).child(back),
    )
    .await)
}

fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}
