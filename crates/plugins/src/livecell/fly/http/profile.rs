//! 账户页：资料、改密、两步验证、可切换的租户与退出。租户组至多列出 `ACCOUNT_TENANT_LIMIT` 个，更多时给出按名称或 id 的搜索框，顶栏「查看全部租户」落到这里时不会为几百个成员租户各渲染一张表单。

use super::forms::FieldIssue;
use super::pages::{render, render_error, sign_in_again};
use super::words::Words;
use super::{authenticated, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::extract::{Query, State};
use axum::response::Response;
use kxed_livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlLabel, HtmlP, ToHtml,
};
use kxed_livecell::fly::account::{
    AccountError, AccountForm, AccountInput, AccountPage, AccountTenant,
};
use kxed_livecell::{Html as Content, MessageArg};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use std::sync::Arc;

/// 账户页一次列出的可切换租户上限；查询多取一个，据此知道还有更多。
const ACCOUNT_TENANT_LIMIT: usize = 20;

/// `return_to` 是顶栏菜单带来的原页地址，「返回后台」与会话失效后的登录都回到那里；`search` 筛选租户组。
#[derive(Default, Deserialize)]
pub(super) struct ProfileQuery {
    return_to: Option<String>,
    search: Option<String>,
}

pub(super) async fn profile(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(query): Query<ProfileQuery>,
) -> Result<Response, Failure> {
    profile_page(&accounts, &words, &session, None, None, &query).await
}

/// 账户页的失败反馈：服务端结论显示在页首，输入问题显示在对应字段旁。
pub(super) enum Feedback {
    Account(AccountError),
    Field(FieldIssue),
}

impl From<AccountError> for Feedback {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

/// 表单提交后重新渲染账户页，不带原页地址与搜索词。
pub(super) async fn profile_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
) -> Result<Response, Failure> {
    let query = ProfileQuery::default();
    profile_page(accounts, words, session, feedback, display_name, &query).await
}

async fn profile_page(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
    query: &ProfileQuery,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let t = |key: &str| words.t(key);
    let mark = |input: AccountInput, form: &str, name: &str| match issue {
        Some(issue) if issue.form == form && issue.field == name => input.error(t(issue.message)),
        _ => input,
    };
    let password = |name: &'static str, key: &str, form: &str, new: bool| {
        let input = if new {
            AccountInput::new_password(name, t(key))
        } else {
            AccountInput::current_password(name, t(key))
        };
        mark(input.required(), form, name)
    };
    let viewer = match authenticated(accounts, session).await {
        Ok(viewer) => viewer,
        Err(Failure(AccountError::SignedOut)) => {
            return Ok(sign_in_again(accounts, query.return_to.as_deref()));
        }
        Err(error) => return Err(error),
    };
    let profile = accounts.service()?.profile(&viewer).await?;
    let notice = session.remove::<String>(super::session::NOTICE_KEY).await?;
    let mut page = super::status::blank(words, "fly-account-title");
    if viewer.impersonator().is_some() {
        let stop = accounts.path("stop-impersonating");
        let name = match profile.display_name.trim() {
            "" => &profile.username,
            _ => &profile.display_name,
        };
        page = super::status::impersonating(page, words, name, stop);
    }
    let page = match (error, notice) {
        (None, Some(notice)) => super::status::with_notice(page, words, &notice),
        _ => super::status::with_error(page, words, error),
    };
    let display_name = display_name.unwrap_or(&profile.display_name);
    let mut page = page
        .user(&profile.display_name, &profile.username)
        .form(
            AccountForm::new(accounts.path("profile"), t("fly-account-save-profile"))
                .heading(t("fly-account-profile"))
                .primary()
                .input(mark(
                    AccountInput::text("display_name", t("fly-account-display-name"), display_name)
                        .required(),
                    "profile",
                    "display_name",
                )),
        )
        .form(
            AccountForm::new(accounts.path("password"), t("fly-account-change-password"))
                .heading(t("fly-account-password"))
                .input(password(
                    "current_password",
                    "fly-account-current-password",
                    "password",
                    false,
                ))
                .input(password(
                    "password",
                    "fly-account-new-password",
                    "password",
                    true,
                ))
                .input(password(
                    "password_confirmation",
                    "fly-account-confirm-password",
                    "password",
                    true,
                )),
        );
    let current = "fly-account-current-password";
    page = page.form(if profile.totp_enabled {
        AccountForm::new(accounts.path("totp-disable"), t("fly-account-totp-disable"))
            .heading(t("fly-account-two-factor"))
            .input(password("current_password", current, "totp-disable", false))
            .input(mark(
                AccountInput::text("code", t("fly-account-code"), "")
                    .autocomplete("one-time-code")
                    .required(),
                "totp-disable",
                "code",
            ))
    } else {
        AccountForm::new(accounts.path("totp-start"), t("fly-account-totp-start"))
            .heading(t("fly-account-two-factor"))
            .input(password("current_password", current, "totp-start", false))
    });
    if accounts.api_tokens_enabled() {
        let card = super::tokens::profile_card(accounts, words, query.return_to.as_deref());
        page = page.card(t("fly-api-tokens-title"), card);
    }
    page = tenant_group(accounts, words, &viewer, query, page).await?;
    let back = query
        .return_to
        .as_deref()
        .and_then(|path| accounts.return_path(path));
    if back.is_some() || viewer.tenant().is_some() || !accounts.home(None).ends_with("/profile") {
        let href = back.unwrap_or_else(|| accounts.home(viewer.tenant()));
        page = page.workspace(href, t("fly-account-back-to-panel"));
    }
    let mut reply = match error {
        Some(error) => render_error(page, session, error).await?,
        None => render(page, session).await?,
    };
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

/// 租户组只放可切换的租户。有搜索框时组首是搜索表单，标题、当前租户与搜索结论写在它上面，切换表单列在其下，没有匹配时组首照样显示；否则标题与当前租户写在第一张切换表单上；没有别的租户时当前租户写进会话组。
async fn tenant_group(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    query: &ProfileQuery,
    mut page: AccountPage,
) -> Result<AccountPage, Failure> {
    let t = |key: &str| words.t(key);
    let service = accounts.service()?;
    let search = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|search| !search.is_empty());
    let mut tenants = service
        .tenants_capped(viewer, search, ACCOUNT_TENANT_LIMIT + 1)
        .await?;
    let capped = tenants.len() > ACCOUNT_TENANT_LIMIT;
    tenants.truncate(ACCOUNT_TENANT_LIMIT);
    let current: Option<AccountTenant> = match viewer.tenant() {
        Some(id) => match tenants.iter().find(|tenant| tenant.id == id) {
            Some(tenant) => Some(tenant.clone()),
            None => service.find_member_tenant(viewer, id).await?,
        },
        None => None,
    };
    let mut current = current.map(|tenant| {
        let name = [("tenant", MessageArg::from(tenant.name))];
        words.t_with("fly-account-current-tenant", &name)
    });
    let others: Vec<AccountTenant> = tenants
        .into_iter()
        .filter(|tenant| viewer.tenant() != Some(tenant.id.as_str()))
        .collect();
    let searchable = capped || search.is_some();
    if searchable {
        let limit = [("count", MessageArg::from(ACCOUNT_TENANT_LIMIT as i64))];
        let outcome = match (search, others.is_empty()) {
            (Some(_), true) => Some(t("fly-account-no-tenant-match")),
            _ if capped => Some(words.t_with("fly-account-tenants-capped", &limit)),
            _ => None,
        };
        let head = SearchHead {
            search,
            current: current.take(),
            outcome,
        };
        page = page.card(
            t("fly-account-tenants"),
            search_form(accounts, words, query, head),
        );
    }
    for (index, tenant) in others.into_iter().enumerate() {
        let name = [("tenant", MessageArg::from(tenant.name.clone()))];
        let switch = words.t_with("fly-account-switch-tenant", &name);
        let form = AccountForm::new(accounts.path("tenant"), switch).hidden("tenant", tenant.id);
        page = page.form(match (searchable, index, current.take()) {
            (false, 0, Some(line)) => form.heading(t("fly-account-tenants")).note(line),
            (false, 0, None) => form.heading(t("fly-account-tenants")),
            _ => form.continues(),
        });
    }
    let logout = AccountForm::new(accounts.path("logout"), t("fly-account-sign-out"))
        .heading(t("fly-account-session"));
    Ok(page.form(match current {
        Some(line) => logout.note(line),
        None => logout,
    }))
}

/// 租户组的组首：搜索词、当前租户一行与搜索结论（没有匹配或只列出前若干个）。
struct SearchHead<'a> {
    search: Option<&'a str>,
    current: Option<String>,
    outcome: Option<String>,
}

/// 普通 GET 表单：搜索不改动账户状态，不需要 CSRF 令牌；原页地址随表单与「清除搜索」带上，「返回后台」不因搜索丢失。
fn search_form(
    accounts: &FlyAccounts,
    words: &Words,
    query: &ProfileQuery,
    head: SearchHead<'_>,
) -> Content {
    let id = "kxed-account-tenant-search";
    let heading = "kxed-account-tenants-heading";
    let note = |text: &str| {
        HtmlP::new()
            .class("kxed-account-note")
            .child(Content::text(text))
    };
    let mut form = HtmlForm::new()
        .attr("method", "get")
        .attr("action", accounts.path("profile"))
        .class("kxed-account-form")
        .attr("role", "search")
        .attr("aria-labelledby", heading)
        .child(
            HtmlH2::new()
                .attr("id", heading)
                .child(Content::text(&words.t("fly-account-tenants"))),
        );
    if let Some(current) = &head.current {
        form = form.child(note(current.as_str()));
    }
    let back = query
        .return_to
        .as_deref()
        .and_then(|path| accounts.return_path(path));
    if let Some(path) = &back {
        let hidden = HtmlInput::new()
            .attr("type", "hidden")
            .attr("name", "return_to");
        form = form.child(hidden.attr("value", path));
    }
    let input = HtmlInput::new()
        .class("kxed-input")
        .attr("type", "search")
        .attr("name", "search")
        .attr("id", id)
        .attr("maxlength", "256")
        .attr("value", head.search.unwrap_or_default());
    let field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .attr("for", id)
                .class("kxed-label")
                .child(Content::text(&words.t("fly-account-tenant-name-or-id"))),
        )
        .child(HtmlDiv::new().class("kxed-input-wrap").child(input));
    let button = HtmlButton::new()
        .attr("type", "submit")
        .class("kxed-button kxed-color-default")
        .child(Content::text(&words.t("fly-account-search-tenants")));
    form = form.child(field).child(button);
    if let Some(outcome) = &head.outcome {
        form = form.child(note(outcome.as_str()));
    }
    if head.search.is_some() {
        let clear = match &back {
            Some(path) => format!(
                "{}?return_to={}",
                accounts.path("profile"),
                utf8_percent_encode(path, NON_ALPHANUMERIC)
            ),
            None => accounts.path("profile"),
        };
        let link = HtmlA::new()
            .class("kxed-link")
            .href(clear)
            .child(Content::text(&words.t("fly-account-clear-search")));
        form = form.child(link);
    }
    form.to_html()
}
