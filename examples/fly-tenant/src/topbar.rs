//! 顶栏末端的账户菜单。render 期间不查库：显示名与租户名是 Panel 在 mount 时经 `FlyAccounts` 取得的资料。

use crate::i18n::MESSAGES;
use kxed::plugins::livecell::sdui::{
    Html, Link, MessageArg, RenderCtx, SchemaRender, UserMenu, Viewer, ViewerProfile,
};

/// 账户页与退出确认页是普通 HTTP 页面，链接整页跳转，不走 Livecell 导航。
pub struct AccountLinks {
    pub profile: String,
    pub sign_out: String,
}

pub fn render(
    ctx: &RenderCtx<'_>,
    viewer: &Viewer,
    profile: &ViewerProfile,
    links: &AccountLinks,
) -> Html {
    let name = profile
        .display_name
        .clone()
        .or_else(|| viewer.subject().map(str::to_owned))
        .unwrap_or_default();
    let mut menu = UserMenu::make(name).align_end();
    if let Some(tenant) = profile.current_tenant() {
        let tenant = vec![("tenant", MessageArg::from(tenant.name.clone()))];
        menu = menu.role(MESSAGES.label_with("order-tools-tenant", tenant));
    }
    let menu = menu
        .link(Link::make(MESSAGES.label("order-tools-account"), links.profile.clone()).external())
        .link(
            Link::make(
                MESSAGES.label("order-tools-sign-out"),
                links.sign_out.clone(),
            )
            .external(),
        );
    ctx.render(menu)
}
