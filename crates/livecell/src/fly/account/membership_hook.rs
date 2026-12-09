use std::future::Future;
use std::pin::Pin;

/// 租户成员角色变更事件，在账户存储提交写入后触发，供上层桥接同步到授权实体存储（如 Cedar `EntityStore`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MembershipChange {
    /// 新增成员关系 `(user_id, tenant_id, role)`。
    Added {
        user_id: i64,
        tenant_id: String,
        role: String,
    },
    /// 更新成员角色（携带变更前角色及该用户是否仍在其他租户保留旧角色）。
    Updated {
        user_id: i64,
        tenant_id: String,
        previous_role: String,
        role: String,
        previous_role_still_held: bool,
    },
    /// 移除成员关系（携带移除前角色及该用户是否仍在其他租户保留该角色）。
    Removed {
        user_id: i64,
        tenant_id: String,
        previous_role: String,
        previous_role_still_held: bool,
    },
}

/// 成员角色变更同步钩子：保持 `kxed-livecell` 不依赖 `kxed-plugins`，由上层插件注入具体实现。
pub trait MembershipSyncHook: Send + Sync + 'static {
    fn on_change<'a>(
        &'a self,
        change: MembershipChange,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}
