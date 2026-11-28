//! `FlyAdmin` 写入成功后记一条 info 事件；target 与内置页面相同，日志平台按它收集与告警。
//! 只记账户 id、动作、租户与角色，不记密码、令牌与两步验证密钥。字段表见 SECURITY.md 的「Fly 账户」。

use super::FlyAdmin;
use kxed_livecell::fly::account::FlyActor;

pub(super) const HANDLER: &str = "handler";
pub(super) const COMMAND: &str = "command";

impl FlyAdmin<'_> {
    /// 一次已生效的写入：`tenant` 与 `role` 只在动作涉及时给出，命令与经 `FlyAccounts::admin()` 取得的 handler 不带 `actor`。
    pub(super) fn record(
        &self,
        action: &'static str,
        user: Option<i64>,
        tenant: Option<&str>,
        role: Option<&str>,
    ) {
        let (source, actor) = (self.source, self.actor.map(FlyActor::id));
        tracing::info!(target: "kxed::livecell::admin", source, actor, action, user, tenant, role, "Fly account administration");
    }
}
