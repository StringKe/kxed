//! 用户管理页「以此用户身份」的辅助判定。

use crate::seed::OPERATIONS;
use kxed::plugins::livecell::FlyAccounts;
use kxed::prelude::*;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Default)]
pub struct Impersonation(Arc<OnceLock<Arc<FlyAccounts>>>);

impl Impersonation {
    pub fn install(&self, accounts: Arc<FlyAccounts>) {
        let _ = self.0.set(accounts);
    }

    #[allow(dead_code)]
    pub async fn is_operator(&self, target: &str) -> Result<bool, AppErr> {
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
