//! 账户域样式。全局搜索、用户菜单、租户切换器与认证页面壳共用一份 CSS，
//! 只有页面真的用到这些组件时才随组件挂上去。

use crate::{Assets, Style};

pub(crate) fn account_style() -> Style {
    crate::style!(file: "assets/account.css")
}

pub(crate) fn account_assets() -> Assets {
    Assets::default().styles([account_style()])
}
