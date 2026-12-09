use crate::livecell::error_response::Exits;
use kxed_core::AppCtx;
use kxed_livecell::Viewer;

/// 结果页的出口：装了 Fly 账户路由时首页是 Panel 落点，会话没有当前租户或路径写的是别的租户时另给账户页用于选租户；否则回站点根。
/// 指向本页的首页链接不给。未登录的访客另得到本页所属 guard 的登录页（带本页地址），这个 guard 没有登录页时不给。
pub(super) fn exits(ctx: &AppCtx, viewer: &Viewer, path: &str, query: Option<&str>) -> Exits {
    let sign_in = (!viewer.is_authenticated())
        .then(|| sign_in_url(ctx, path, query))
        .flatten();
    #[cfg(feature = "livecell-fly")]
    if let Some(accounts) = ctx.app_state().get::<crate::livecell::FlyAccounts>() {
        let home = accounts.home(viewer.tenant());
        return Exits {
            home: (home != path).then_some(home),
            account: (viewer.is_authenticated()
                && !accounts.tenancy().is_single()
                && (viewer.tenant().is_none() || accounts.is_other_tenant_path(path, viewer)))
            .then(|| accounts.path("profile")),
            sign_in,
            brand: accounts.effective_brand_html(Some(path), &kxed_livecell::Language::default()),
        };
    }
    Exits {
        home: (path != "/").then(|| "/".to_string()),
        account: None,
        sign_in,
        brand: None,
    }
}

/// 与认证层的 302 同一个落点：本页的 primary guard 登记的登录页，Fly 登记的是账户所属 guard 的 `{base}/login`。
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
fn sign_in_url(ctx: &AppCtx, path: &str, query: Option<&str>) -> Option<String> {
    let guards = ctx.app_state().get::<crate::auth::AuthGuards>()?;
    let login = guards.login_page(guards.guard_for_path(path)?)?;
    let target = match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path.to_string(),
    };
    Some(crate::auth::login_url(login, &target))
}

#[cfg(not(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth"))))]
fn sign_in_url(_ctx: &AppCtx, _path: &str, _query: Option<&str>) -> Option<String> {
    None
}
