//! 账户域样式按组件分三份：全局搜索、顶栏的用户菜单与租户切换器、简单页面壳与其中的 TOTP 启用流程，只有页面真的用到这些组件时才随组件挂上去。

use crate::sdui::Assets;

pub(crate) fn search_assets() -> Assets {
    Assets::default().styles([crate::sdui::style!(file: "assets/global-search.css")])
}

pub(crate) fn menu_assets() -> Assets {
    Assets::default().styles([crate::sdui::style!(file: "assets/account-menus.css")])
}

pub(crate) fn page_assets() -> Assets {
    Assets::default().styles([crate::sdui::style!(file: "assets/account-page.css")])
}
