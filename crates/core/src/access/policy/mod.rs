//! 对象级授权：按资源类型登记 [`Policy`]，handler 与 WebSocket 用 `ctx.authorize(action, &resource)` 判定当前请求的身份；
//! Task、Resident 与 Livecell 页面没有请求身份，用 `ctx.authorize_as(&identity, action, &resource)` 代发起方判定。
//! 角色与权限只看身份，Policy 再看具体对象（例如是否作者本人），两者都在服务端判定，隐藏按钮不能代替它。

#[cfg(test)]
mod as_tests;
mod context;
mod registry;
#[cfg(test)]
mod tests;

pub use registry::PolicyRegistry;

use super::Grants;
use crate::{AppErr, Identity};
use std::future::Future;

/// 一种资源的授权规则，对应 Laravel 的 Policy。`action` 是业务动作名（`"view"`、`"update"`），
/// `grants` 是当前身份经 `GuardAccess` 取得、并按 token abilities 收窄后的角色与权限。
/// ```
/// use kxed_core::access::{Decision, Grants, Policy};
/// use kxed_core::Identity;
///
/// struct Post {
///     author: String,
/// }
///
/// struct PostPolicy;
///
/// impl Policy<Post> for PostPolicy {
///     async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
///         match action {
///             "view" => Decision::Allow,
///             "update" => (grants.has_permission("posts.update") && post.author == who.subject()).into(),
///             _ => Decision::Deny,
///         }
///     }
/// }
/// ```
pub trait Policy<R>: Send + Sync + 'static
where
    R: Send + Sync + 'static,
{
    fn check(
        &self,
        who: &Identity,
        grants: &Grants,
        action: &str,
        resource: &R,
    ) -> impl Future<Output = Decision> + Send;
}

/// 一次判定的结论。`ctx.authorize` 把它变成响应：`Deny` 403 `forbidden`，`NotFound` 与记录不存在逐字节相同的 404 `not_found`，
/// `Unavailable` 503 `authorization_unavailable`（判定依赖故障，可重试）。布尔值经 `into()` 转成 `Allow` 或 `Deny`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    NotFound,
    Unavailable,
}

impl Decision {
    pub(crate) fn into_result(self) -> Result<(), AppErr> {
        match self {
            Self::Allow => Ok(()),
            Self::Deny => Err(AppErr::forbidden()),
            Self::NotFound => Err(AppErr::not_found()),
            Self::Unavailable => Err(AppErr::authorization_unavailable()),
        }
    }
}

impl From<bool> for Decision {
    fn from(allowed: bool) -> Self {
        if allowed {
            Self::Allow
        } else {
            Self::Deny
        }
    }
}
