//! 用户管理页的「以此用户身份」：只给别人、启用中且不是运维的账户；最终准入在宿主的确认页与提交上由 Policy 判定。

use super::presentation::value;
use super::{TenantRoles, UsersResource};
use crate::fly::account::AccountRecord;
use crate::fly::ResourceError;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

/// 一次读运维租户成员的条数；运维账户通常只有几个，一页就读完。
const OPERATOR_PAGE: u64 = 200;

impl<R: TenantRoles> UsersResource<R> {
    /// 每行加「以此用户身份」，链到 `path?user=<id>` 的确认页；调用者自己、停用的账户与运维账户没有这个动作。确认页由宿主挂载并经 Policy 准入。
    pub fn with_impersonation(mut self, path: impl Into<Arc<str>>) -> Self {
        self.impersonate = Some(path.into());
        self
    }

    pub(super) fn value(
        &self,
        account: &AccountRecord,
        actor: i64,
        operators: &HashSet<i64>,
    ) -> Value {
        let path = self
            .impersonate
            .as_deref()
            .filter(|_| !operators.contains(&account.id));
        value(account, actor, path)
    }

    /// 运维租户里持有运维角色的账户：运维彼此平级，模拟另一个运维等于取得他的全部操作，所以不给这个动作；没开模拟登录时不读。
    pub(super) async fn operator_ids(&self) -> Result<HashSet<i64>, ResourceError> {
        let mut ids = HashSet::new();
        if self.impersonate.is_none() {
            return Ok(ids);
        }
        let admin = self.accounts.admin()?;
        let mut after = None;
        loop {
            let members = admin
                .list_members_in_tenant(&self.operators.tenant, after, OPERATOR_PAGE)
                .await?;
            let operators = members
                .iter()
                .filter(|member| self.operators.roles.contains(&member.role));
            ids.extend(operators.map(|member| member.account.id));
            if (members.len() as u64) < OPERATOR_PAGE {
                return Ok(ids);
            }
            after = members.last().map(|member| member.account.id);
        }
    }
}
