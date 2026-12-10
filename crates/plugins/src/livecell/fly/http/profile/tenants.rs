use super::ProfileQuery;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::Failure;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlLabel, HtmlP, ToHtml,
};
use kxed_livecell::fly::account::{AccountForm, AccountPage, AccountTenant};
use kxed_livecell::{Html as Content, MessageArg};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// 账户页一次列出的可切换租户上限；查询多取一个，据此知道还有更多。
const ACCOUNT_TENANT_LIMIT: usize = 20;

/// 租户组只放可切换的租户。有搜索框时组首是搜索表单，标题、当前租户与搜索结论写在它上面，切换表单列在其下，没有匹配时组首照样显示；否则标题与当前租户写在第一张切换表单上；没有别的租户时当前租户写进会话组。
pub(super) async fn tenant_group(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    query: &ProfileQuery,
    mut page: AccountPage,
) -> Result<AccountPage, Failure> {
    let t = |key: &str| words.t(key);
    let logout = || {
        AccountForm::new(accounts.path("logout"), t("fly-account-sign-out"))
            .heading(t("fly-account-session"))
    };
    if accounts.tenancy().is_single() {
        return Ok(page.form(logout()));
    }
    let service = accounts.service()?;
    let search = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|search| !search.is_empty());
    if search.is_some() && service.tenants_capped(viewer, None, 2).await?.len() <= 1 {
        return Ok(page.form(logout()));
    }
    let mut tenants = service
        .tenants_capped(viewer, search, ACCOUNT_TENANT_LIMIT + 1)
        .await?;
    if search.is_none() && tenants.len() <= 1 {
        return Ok(page.form(logout()));
    }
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
    Ok(page.form(match current {
        Some(line) => logout().note(line),
        None => logout(),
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
        .attr("autocomplete", "off")
        .attr("data-1p-ignore", "true")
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
