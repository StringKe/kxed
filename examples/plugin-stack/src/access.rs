//! 角色来源：JWT 已由受信任的签发方签名，`role` claim 直接作为角色，不再查库。

use kxed::access::{AccessError, AccessFuture, Grants, GuardAccess};
use kxed::identity::Identity;

pub(crate) struct ClaimRoles;

impl GuardAccess for ClaimRoles {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        let roles = identity.metadata("role").map(str::to_owned);
        Box::pin(async move {
            Grants::new(roles, std::iter::empty::<&str>()).map_err(AccessError::from)
        })
    }
}
