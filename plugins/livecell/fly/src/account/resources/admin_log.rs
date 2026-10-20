//! 用户管理页与成员页授予或改变访问的写入成功后各记一条 info 事件，target 与 `fly` 运维命令相同，日志平台按它收集与告警；
//! 只记账户 id、动作、租户与角色，不记密码、令牌与两步验证密钥。字段表见 SECURITY.md 的「Fly 账户」。

const TARGET: &str = "kxed::livecell::admin";

/// 一次已生效的写入：`operator`（调用者的账户 id）在 `source` 页面上对账户 `user` 做了 `action`，`tenant` 与 `role` 只在动作涉及时给出。
pub(super) fn record(
    source: &'static str,
    operator: i64,
    action: &'static str,
    user: i64,
    tenant: Option<&str>,
    role: Option<&str>,
) {
    tracing::info!(target: TARGET, source, operator, action, user, tenant, role, "Fly account administration");
}
