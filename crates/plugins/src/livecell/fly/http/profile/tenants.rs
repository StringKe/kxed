use super::ProfileQuery;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::Failure;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountForm, AccountPage, AccountTenant};
use kxed_livecell::MessageArg;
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
    let hide_switcher = |memberships: &[AccountTenant]| match memberships {
        [] => true,
        [only] => viewer.tenant() == Some(only.id.as_str()),
        _ => false,
    };
    if search.is_some() && hide_switcher(&service.tenants_capped(viewer, None, 2).await?) {
        return Ok(page.form(logout()));
    }
    let mut tenants = service
        .tenants_capped(viewer, search, ACCOUNT_TENANT_LIMIT + 1)
        .await?;
    if search.is_none() && hide_switcher(&tenants) {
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
) -> RenderedFragment {
    let action = accounts.path("profile");
    let tenants_heading = words.t("fly-account-tenants");
    let label_text = words.t("fly-account-tenant-name-or-id");
    let search_button = words.t("fly-account-search-tenants");
    let back = query
        .return_to
        .as_deref()
        .and_then(|path| accounts.return_path(path));
    let clear_href = head.search.map(|_| match &back {
        Some(path) => format!(
            "{action}?return_to={}",
            utf8_percent_encode(path, NON_ALPHANUMERIC)
        ),
        None => action.clone(),
    });
    let clear_label = head.search.map(|_| words.t("fly-account-clear-search"));
    RenderedFragment::render(|sink| {
        let current = head.current.as_deref();
        let back_str = back.as_deref();
        let search_val = head.search.unwrap_or_default();
        let outcome = head.outcome.as_deref();
        let clear_pair = clear_href.as_deref().zip(clear_label.as_deref());
        sink.render(kxed_view::view! {
            <form
                method="get"
                action={action.as_str()}
                class="kxed-account-form"
                role="search"
                aria-labelledby="kxed-account-tenants-heading"
            >
                <h2 id="kxed-account-tenants-heading">{tenants_heading.as_str()}</h2>
                @match current {
                    Some(text) => {
                        <p class="kxed-account-note">{text}</p>
                    },
                    None => {},
                }
                @match back_str {
                    Some(path) => {
                        <input type="hidden" name="return_to" value={path}>
                    },
                    None => {},
                }
                <div class="kxed-field">
                    <label for="kxed-account-tenant-search" class="kxed-label">
                        {label_text.as_str()}
                    </label>
                    <div class="kxed-input-wrap">
                        <input
                            class="kxed-input"
                            type="search"
                            name="search"
                            id="kxed-account-tenant-search"
                            autocomplete="off"
                            data-1p-ignore="true"
                            maxlength="256"
                            value={search_val}
                        >
                    </div>
                </div>
                <button type="submit" class="kxed-button kxed-color-default">
                    {search_button.as_str()}
                </button>
                @match outcome {
                    Some(text) => {
                        <p class="kxed-account-note">{text}</p>
                    },
                    None => {},
                }
                @match clear_pair {
                    Some((clear, clear_text)) => {
                        <a class="kxed-link" href={clear}>{clear_text}</a>
                    },
                    None => {},
                }
            </form>
        });
    })
}
