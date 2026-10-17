//! 顶栏的缺省账户菜单：用户菜单链到账户页与退出确认页，成员租户多于一个时另挂租户切换器。
//! Livecell 页面拿不到账户表单的 session CSRF 令牌，切换与退出都落到账户页的确认表单上，由那里的 POST 完成。

use super::AccountLinks;
use kxed_livecell_sdui::{
    Html, Link, RenderCtx, SchemaRender, TenantChoice, TenantSwitcher, UserMenu, ViewerProfile,
    ViewerTenant,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// 顶栏切换器最多列出的租户数，含当前租户；更多的租户经「查看全部」到账户页选择。
const MENU_TENANT_LIMIT: usize = 5;

impl AccountLinks {
    /// 缺省账户菜单的各个顶栏槽位：租户切换器（成员租户多于一个时）与用户菜单。`return_to` 是当前页的站内地址，
    /// 确认页的「返回」回到那里；`Panel::tools` 自己组合顶栏时也用它，传 `None` 时返回租户首页。
    pub fn menu(
        &self,
        ctx: &RenderCtx<'_>,
        profile: &ViewerProfile,
        return_to: Option<&str>,
    ) -> Vec<Html> {
        let back = return_to
            .map(|path| format!("return_to={}", utf8_percent_encode(path, NON_ALPHANUMERIC)));
        let mut slots = Vec::new();
        let mut menu = UserMenu::from_profile(profile)
            .key("fly-account")
            .align_end();
        if profile.tenants.len() > 1 {
            slots.push(ctx.render(self.tenant_switcher(profile, back.clone())));
        } else if let Some(tenant) = profile.current_tenant() {
            menu = menu.subtitle(tenant.name.clone());
        }
        let logout = match &back {
            Some(back) => format!("{}?{back}", self.logout),
            None => self.logout.clone(),
        };
        let menu = menu
            .link(link("fly-account-title", self.profile.clone()))
            .link(link("fly-account-sign-out", logout));
        slots.push(ctx.render(menu));
        slots
    }

    /// 当前租户排在最前，其余按资料里的顺序取到上限为止；超出上限时末项链到账户页的完整租户列表。
    fn tenant_switcher(&self, profile: &ViewerProfile, back: Option<String>) -> TenantSwitcher {
        let current = profile.tenants.iter().filter(|tenant| tenant.current);
        let others = profile.tenants.iter().filter(|tenant| !tenant.current);
        let shown = current
            .take(1)
            .chain(others)
            .take(MENU_TENANT_LIMIT)
            .map(choice);
        let confirm = self.tenant.clone();
        let mut switcher = TenantSwitcher::make(shown)
            .key("fly-tenant")
            .heading(crate::i18n::msg("fly-account-tenants"))
            .align_end()
            .external()
            .url_using(move |tenant| {
                let tenant = utf8_percent_encode(tenant.id(), NON_ALPHANUMERIC);
                match &back {
                    Some(back) => format!("{confirm}?tenant={tenant}&{back}"),
                    None => format!("{confirm}?tenant={tenant}"),
                }
            });
        if profile.tenants.len() > MENU_TENANT_LIMIT {
            switcher = switcher.more(link("fly-account-all-tenants", self.profile.clone()));
        }
        switcher
    }
}

fn choice(tenant: &ViewerTenant) -> TenantChoice {
    TenantChoice::new(tenant.id.clone(), tenant.name.clone()).current_if(tenant.current)
}

fn link(label: &'static str, url: String) -> Link {
    Link::make(crate::i18n::msg(label), url).external()
}
