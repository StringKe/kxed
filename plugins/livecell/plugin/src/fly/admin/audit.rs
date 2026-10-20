//! `FlyAdmin` 写入前按登记核对角色，写入成功后记一条 info 事件；target 与内置页面相同，日志平台按它收集与告警。
//! 只记账户 id、动作、租户与角色，不记密码、令牌与两步验证密钥。字段表见 SECURITY.md 的「Fly 账户」。

use super::FlyAdmin;
use kxed_core::AppErr;

pub(super) const HANDLER: &str = "handler";
pub(super) const COMMAND: &str = "command";
/// 登记了 `with_roles` 而角色不在其中时的 code。
const UNKNOWN_ROLE_CODE: &str = "fly_role_unknown";

impl FlyAdmin<'_> {
    /// 一次已生效的写入：`tenant` 与 `role` 只在动作涉及时给出，命令与没写 `operator` 的 handler 不带操作者。
    pub(super) fn record(
        &self,
        action: &'static str,
        user: Option<i64>,
        tenant: Option<&str>,
        role: Option<&str>,
    ) {
        let (source, operator) = (self.source, self.operator);
        tracing::info!(target: "kxed::livecell::admin", source, operator, action, user, tenant, role, "Fly account administration");
    }

    /// 与 `fly member` 命令的 `--role` 同一份清单：写错大小写不会静默生成一个没有权限的角色；没有登记时不限。
    pub(super) fn check_role(&self, tenant: &str, role: &str) -> Result<(), AppErr> {
        let accounts = self.accounts;
        let Some(allowed) = accounts.and_then(|accounts| accounts.ungrantable(tenant, role)) else {
            return Ok(());
        };
        Err(AppErr::unprocessable(format!(
            "role {role} is not a role registered for tenant {tenant}; choose one of: {}",
            allowed.join(", ")
        ))
        .with_code(UNKNOWN_ROLE_CODE))
    }
}
