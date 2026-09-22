//! `ViewerProfile` 到账户组件的适配。外部身份类型的字段访问只出现在这一处，
//! 身份层调整形状时改动不扩散到菜单与切换器的渲染代码。

use super::menu::UserMenu;
use super::tenant::{TenantChoice, TenantSwitcher};
use crate::{ViewerProfile, ViewerTenant};

/// 资料里没有显示名时触发器上的兜底文字，调用方用 `UserMenu::label` 覆盖。
pub const DEFAULT_ACCOUNT_LABEL: &str = "Account";

impl UserMenu {
    /// 按 viewer 资料建用户菜单：显示名、头像与角色一次填齐，动作与链接另行追加。
    pub fn from_profile(profile: &ViewerProfile) -> Self {
        let name = profile
            .display_name
            .clone()
            .unwrap_or_else(|| DEFAULT_ACCOUNT_LABEL.to_string());
        let mut menu = Self::make(name);
        if let Some(avatar) = profile.avatar_url.as_deref() {
            menu = menu.avatar(avatar.to_string());
        }
        menu.roles(profile.roles.iter().cloned())
    }
}

impl TenantSwitcher {
    /// 按 viewer 资料建租户切换器。数据隔离的免责声明见 `TenantSwitcher::make`。
    pub fn from_profile(profile: &ViewerProfile) -> Self {
        Self::make(profile.tenants.iter().map(tenant_choice))
    }
}

fn tenant_choice(tenant: &ViewerTenant) -> TenantChoice {
    TenantChoice::new(tenant.id.clone(), tenant.name.clone()).current_if(tenant.current)
}
