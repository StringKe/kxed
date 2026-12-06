//! 用户管理页「以此用户身份」的准入：只给运维租户里的 `operator`，目标不能是自己，也不能是运维租户的成员。
//! 运维彼此平级，模拟另一个运维等于取得他的全部操作。账户句柄在 `with_panels` 回调里才就绪，Policy 登记得更早，所以经 `OnceLock` 交接。

use crate::roles::OPERATOR;
use crate::seed::OPERATIONS;
use kxed::identity::Identity;
use kxed::plugins::auth::AuthPrincipal;
use kxed::plugins::livecell::FlyAccounts;
use kxed::prelude::*;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Default)]
pub struct Impersonation(Arc<OnceLock<Arc<FlyAccounts>>>);

impl Impersonation {
    pub fn install(&self, accounts: Arc<FlyAccounts>) {
        let _ = self.0.set(accounts);
    }

    /// 目标是否在运维租户里；读不到账户时按不可用处理，不放行。
    async fn is_operator(&self, target: &str) -> Result<bool, AppErr> {
        let accounts = self
            .0
            .get()
            .ok_or_else(|| AppErr::wiring("the Fly accounts are not ready"))?;
        let Ok(user) = target.parse::<i64>() else {
            return Ok(false);
        };
        Ok(accounts
            .admin()?
            .find_role_in_tenant(user, OPERATIONS)
            .await?
            .is_some())
    }
}

impl Policy<AuthPrincipal> for Impersonation {
    async fn check(
        &self,
        who: &Identity,
        grants: &Grants,
        action: &str,
        target: &AuthPrincipal,
    ) -> Decision {
        let operator = who.tenant() == Some(OPERATIONS) && grants.has_role(OPERATOR);
        if action != "impersonate" || !operator || target.subject == who.subject() {
            return Decision::Deny;
        }
        match self.is_operator(&target.subject).await {
            Ok(privileged) => (!privileged).into(),
            Err(_) => Decision::Unavailable,
        }
    }
}
