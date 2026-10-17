//! 顶栏的缺省账户菜单：用户菜单链到账户页与退出确认页，成员租户多于一个时另挂租户切换器。
//! Livecell 页面拿不到账户表单的 session CSRF 令牌，切换与退出都落到账户页的确认表单上，由那里的 POST 完成。

use super::AccountLinks;
use kxed_livecell_sdui::{
    Html, Link, RenderCtx, SchemaRender, TenantSwitcher, UserMenu, ViewerProfile,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub(super) fn account_menu(
    ctx: &RenderCtx<'_>,
    links: &AccountLinks,
    profile: &ViewerProfile,
) -> Vec<Html> {
    let mut slots = Vec::new();
    let mut menu = UserMenu::from_profile(profile)
        .key("fly-account")
        .align_end();
    if profile.tenants.len() > 1 {
        let confirm = links.switch_tenant.clone();
        let switcher = TenantSwitcher::from_profile(profile)
            .key("fly-tenant")
            .heading(crate::i18n::msg("fly-account-tenants"))
            .align_end()
            .external()
            .url_using(move |tenant| {
                let tenant = utf8_percent_encode(tenant.id(), NON_ALPHANUMERIC);
                format!("{confirm}?tenant={tenant}")
            });
        slots.push(ctx.render(switcher));
    } else if let Some(tenant) = profile.current_tenant() {
        menu = menu.subtitle(tenant.name.clone());
    }
    let link = |label: &'static str, url: &str| {
        Link::make(crate::i18n::msg(label), url.to_string()).external()
    };
    let menu = menu
        .link(link("fly-account-title", &links.profile))
        .link(link("fly-account-sign-out", &links.sign_out));
    slots.push(ctx.render(menu));
    slots
}
