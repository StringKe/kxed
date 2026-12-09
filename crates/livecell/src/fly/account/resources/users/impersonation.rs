//! 用户管理页的「以此用户身份」：最终准入与护栏由宿主 `kxed_core::auth::Authorizer` 判定。

use super::presentation::value;
use super::UsersResource;
use crate::fly::account::AccountRecord;
use serde_json::Value;
use std::sync::Arc;

impl UsersResource {
    /// 每行加「以此用户身份」，链到 `path?user=<id>` 的确认页；调用者自己与停用的账户没有这个动作。确认页由宿主挂载并经 `Authorizer` 准入。
    pub fn with_impersonation(mut self, path: impl Into<Arc<str>>) -> Self {
        self.impersonate = Some(path.into());
        self
    }

    pub(super) fn value(&self, account: &AccountRecord, actor: i64) -> Value {
        value(account, actor, self.impersonate.as_deref())
    }
}
