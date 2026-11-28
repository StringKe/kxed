//! 角色来源：JWT 已由受信任的签发方签名，`role` claim 直接作为角色，不再查库。

use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::identity::Identity;

pub(crate) struct ClaimRoles;

impl GuardAccess for ClaimRoles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only(identity.metadata("role"))?)
    }
}
