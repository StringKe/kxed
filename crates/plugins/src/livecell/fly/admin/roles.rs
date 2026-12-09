//! `FlyAdmin` 写入前辅助校验（授权裁决统一归口 `core::auth::Authorizer`，此处不再维护 `ManagerGuard`/`Operators`）。

use super::FlyAdmin;
use kxed_core::AppErr;

impl<'a> FlyAdmin<'a> {
    pub(super) fn check_role(&self, _tenant: &str, _role: &str) -> Result<(), AppErr> {
        Ok(())
    }

    pub(super) async fn check_grant(&self, _tenant: &str, _role: &str) -> Result<(), AppErr> {
        Ok(())
    }

    pub(super) async fn check_operator(&self) -> Result<(), AppErr> {
        Ok(())
    }
}
