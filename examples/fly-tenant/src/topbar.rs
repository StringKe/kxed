//! 顶栏末端的账户菜单。render 期间不查库：当前租户取自认证 Viewer，切换租户与退出登录在账户页完成。

use crate::i18n::{label, label_with};
use kxed::plugins::livecell::sdui::{
    Html, Link, MessageArg, RenderCtx, SchemaRender, UserMenu, Viewer,
};

/// `account` 是账户页地址；账户页是普通 HTTP 页面，链接整页跳转，不走 Livecell 导航。
pub fn render(ctx: &RenderCtx<'_>, viewer: &Viewer, account: &str) -> Html {
    let mut menu = UserMenu::make(label("order-tools-account")).align_end();
    if let Some(tenant) = viewer.tenant() {
        let tenant = vec![("tenant", MessageArg::from(tenant))];
        menu = menu.role(label_with("order-tools-tenant", tenant));
    }
    let menu = menu
        .link(Link::make(label("order-tools-switch-tenant"), account.to_owned()).external())
        .link(Link::make(label("order-tools-account"), account.to_owned()).external());
    ctx.render(menu)
}
