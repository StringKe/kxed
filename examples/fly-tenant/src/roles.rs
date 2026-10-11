//! 当前租户的成员角色接成 `require_role` 用的 `Grants`：应用新增的 handler 里写 `ctx.require_role("admin").await?`。

use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::identity::Identity;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use std::sync::Arc;

/// 没选租户或不是成员时没有角色；每次检查都重读成员表，移出租户或改角色在下一次检查时生效。
pub(crate) struct MemberRoles(pub(crate) Arc<SeaOrmAccountService>);

impl GuardAccess for MemberRoles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let (Ok(user), Some(tenant)) = (identity.subject().parse::<i64>(), identity.tenant())
        else {
            return Ok(Grants::default());
        };
        let role = self
            .0
            .role(user, tenant)
            .await
            .map_err(|_| AccessError::Unavailable)?;
        Ok(Grants::roles_only(role)?)
    }
}

#[cfg(test)]
mod tests {
    use super::MemberRoles;
    use crate::db;
    use kxed::access::GuardAccess;
    use kxed::identity::{GuardName, Identity};
    use kxed::plugins::livecell::fly::account::NewAccount;
    use kxed::plugins::livecell::fly::seaorm::account::{PasswordParams, TotpKey};
    use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
    use std::sync::Arc;

    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn identity(user: i64, tenant: &str) -> Identity {
        Identity::new(GuardName::new("user").unwrap(), user.to_string(), "session")
            .unwrap()
            .with_tenant(tenant)
            .unwrap()
    }

    /// `require_role("admin")` 判的是当前租户的成员角色：本租户 admin 放行，member 与别的租户 403，改角色下一次检查即生效。
    #[test]
    fn require_role_follows_the_membership_of_the_current_tenant() {
        kxed::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let key = TotpKey::from_hex(TOTP_KEY).unwrap();
                let params = PasswordParams::new(8, 1, 1, None).unwrap();
                let accounts =
                    SeaOrmAccountService::new(db::memory().await, key, "kxed-fly-tenant")
                        .unwrap()
                        .password_params(params)
                        .unwrap();
                for (id, name) in crate::seed::TENANTS {
                    accounts.create_tenant(id, name).await.unwrap();
                }
                let mut ids = Vec::new();
                for (username, role) in [("alice", "admin"), ("bob", "member")] {
                    let account = NewAccount {
                        username,
                        display_name: username,
                        password: "roles-test-password",
                    };
                    let id = accounts.create_user(account).await.unwrap();
                    accounts.add_member(id, "acme", role).await.unwrap();
                    ids.push(id);
                }
                let [alice, bob] = ids.try_into().unwrap();
                let accounts = Arc::new(accounts);
                let roles = MemberRoles(accounts.clone());
                let admin = |user, tenant| {
                    let roles = &roles;
                    async move {
                        let grants = roles.grants(&identity(user, tenant)).await.unwrap();
                        grants
                            .require_role("admin")
                            .map_err(|error| error.status().as_u16())
                    }
                };

                assert_eq!(admin(alice, "acme").await, Ok(()));
                assert_eq!(admin(bob, "acme").await, Err(403));
                assert_eq!(admin(alice, "globex").await, Err(403));
                accounts.remove_member(bob, "acme").await.unwrap();
                accounts.add_member(bob, "acme", "admin").await.unwrap();
                assert_eq!(admin(bob, "acme").await, Ok(()));
            });
    }
}
