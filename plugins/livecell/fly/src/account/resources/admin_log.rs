//! 用户管理页与成员页授予或改变访问的写入成功后各记一条 info 事件，target 与 `fly` 运维命令相同，日志平台按它收集与告警；
//! 只记账户 id、动作、租户与角色，不记密码、令牌与两步验证密钥。字段表见 SECURITY.md 的「Fly 账户」。

use crate::account::account_id;
use kxed_livecell_sdui::Viewer;

const TARGET: &str = "kxed::livecell::admin";

/// 一次已生效的写入：`actor`（页面上调用者的账户 id，模拟期间是被模拟的账户）在 `source` 页面上对账户 `user` 做了 `action`；
/// `impersonator` 是模拟期间的真实操作者，`tenant` 与 `role` 只在动作涉及时给出。
pub(super) fn record(
    source: &'static str,
    actor: i64,
    impersonator: Option<i64>,
    action: &'static str,
    user: i64,
    tenant: Option<&str>,
    role: Option<&str>,
) {
    tracing::info!(target: TARGET, source, actor, impersonator, action, user, tenant, role, "Fly account administration");
}

/// 模拟期间页面 viewer 背后的真实操作者；与 viewer 同属一套账户，按同一规则解析账户 id。
pub(super) fn impersonator_of(viewer: &Viewer) -> Option<i64> {
    viewer.impersonator().and_then(account_id)
}
