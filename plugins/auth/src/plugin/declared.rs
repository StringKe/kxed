use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::GuardName;

/// `AuthPlugin` 在 `declare` 里发布的 guard 声明，其他 plugin 的 `check_config` 经 `ProcessLocalProbe::published` 读到。
/// `auth.default_guard` 总是已声明：没有同名的 `guard(..)` 时它就是缺省 guard。
pub struct DeclaredGuards {
    pub(super) named: Vec<GuardName>,
}

impl DeclaredGuards {
    pub fn contains(&self, guard: &GuardName, default_guard: &GuardName) -> bool {
        guard == default_guard || self.named.contains(guard)
    }

    /// 给 `guard` 登记登录页的 plugin 在预检里调用，与 AuthPlugin 启动封存登记时报同一个配置错误。
    pub fn check_login_page(
        &self,
        guard: &GuardName,
        login: &str,
        default_guard: &GuardName,
    ) -> PluginResult {
        if self.contains(guard, default_guard) {
            return Ok(());
        }
        Err(undeclared_login_page(guard, login))
    }
}

pub(super) fn undeclared_login_page(guard: &GuardName, login: &str) -> PluginError {
    PluginError::config(format!(
        "login page {login} is registered for authentication guard {guard}, which is not declared"
    ))
}
