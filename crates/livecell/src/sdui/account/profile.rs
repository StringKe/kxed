//! `ViewerProfile` 到账户组件的适配。外部身份类型的字段访问只出现在这一处，身份层调整形状时改动不扩散到菜单与切换器的渲染代码。

use super::menu::UserMenu;
use super::tenant::{TenantChoice, TenantSwitcher};
use crate::sdui::{ViewerProfile, ViewerTenant};

/// 资料里没有显示名时触发器上兜底文字的目录 key，调用方用 `UserMenu::label` 覆盖。
pub const DEFAULT_ACCOUNT_LABEL: &str = "sdui-account";

impl UserMenu {
    /// 按 viewer 资料建用户菜单：显示名、头像一次填齐，角色写成菜单头的副标题，动作与链接另行追加。
    pub fn from_profile(profile: &ViewerProfile) -> Self {
        let mut menu = match profile.display_name.clone() {
            Some(name) => Self::make(name),
            None => Self::make(crate::sdui::i18n::msg(DEFAULT_ACCOUNT_LABEL)),
        };
        if let Some(avatar) = profile.avatar_url.as_deref() {
            menu = menu.avatar(avatar.to_string());
        }
        menu.subtitles(profile.roles.iter().cloned())
    }
}

impl TenantSwitcher {
    /// 按 viewer 资料建租户切换器，条目去向与数据隔离的说明见 [`TenantSwitcher`]。
    pub fn from_profile(profile: &ViewerProfile) -> Self {
        Self::make(profile.menu_tenants.iter().map(tenant_choice))
    }
}

fn tenant_choice(tenant: &ViewerTenant) -> TenantChoice {
    TenantChoice::new(tenant.id.clone(), tenant.name.clone()).with_current(tenant.current)
}
