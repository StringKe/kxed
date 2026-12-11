//! 租户管理员把已有账户按用户名加进 `{tenant}`：这是 mutation `members.invite`，页面、`ctx.call` 与 `POST /api/t/{tenant}/invite` 共用它。
//! 调用者取自调用身份（`ctx.viewer()`），不收请求里传来的调用者 id；`admin_of` 取得的管理面按成员页同一组上限判定，越权是 403 `fly_account_denied`，什么都不写。

use kxed::prelude::*;

#[cfg(test)]
pub const ROUTE: &str = "/api/t/{tenant}/invite";

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct InviteMember {
    pub tenant: String,
    pub username: String,
    pub role: String,
}

/// 未登录 401 `unauthorized`；viewer 不属于账户 guard、凭据是收窄了 abilities 的 token、邀请者不是这个租户的管理员或给的角色高于他自己时 403 `fly_account_denied`；
/// 用户名不存在 404，角色不在 `Roles` 里 422 `fly_invalid_role`。REST 路由直接从路径拼入 `{tenant}` 并返回 204。
#[mutation(name = "members.invite", post = "/api/t/{tenant}/invite", status = 204)]
pub async fn invite_member(ctx: &AppCtx, input: InviteMember) -> Result<(), AppErr> {
    let viewer = ctx.viewer()?;
    let accounts = ctx.fly_accounts()?;
    let admin = accounts.admin_of(&viewer).await?;
    let is_tenant_admin = viewer.tenant() == Some(input.tenant.as_str())
        && accounts.member_role_of(&viewer).await?.as_deref() == Some(crate::roles::ADMIN);
    if !is_tenant_admin {
        return Err(AppErr::new(
            StatusCode::FORBIDDEN,
            "only a tenant admin may invite members",
        )
        .with_code("fly_account_denied"));
    }
    if !crate::roles::BUSINESS_ROLES.contains(&input.role.as_str()) {
        return Err(
            AppErr::unprocessable("role must be admin or member").with_code("fly_invalid_role")
        );
    }
    let user = admin.require_user_id(&input.username).await?;
    admin
        .add_member_in_tenant(user, &input.tenant, &input.role)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{invite_member, InviteMember};
    use crate::acting::acting;
    use crate::db;
    use kxed::plugins::livecell::fly::account::NewAccount;
    use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts};
    use kxed::plugins::seaorm::SeaOrmPlugin;
    use kxed::prelude::*;
    use kxed::testing::PluginHarness;

    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const PASSWORD: &str = "invite-test-password";

    fn invite(tenant: &str, username: &str, role: &str) -> InviteMember {
        InviteMember {
            tenant: tenant.to_owned(),
            username: username.to_owned(),
            role: role.to_owned(),
        }
    }

    async fn create(accounts: &FlyAccounts, username: &str) -> String {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        let id = accounts.admin().unwrap().create_user(account).await;
        id.unwrap().to_string()
    }

    fn code(error: &AppErr) -> (StatusCode, Option<&str>) {
        (error.status(), error.code())
    }

    #[test]
    fn a_tenant_admin_invites_and_everyone_else_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("fly.sqlite").display()
        );
        let plugin =
            FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders", db::account_tables())
                .unwrap();
        let harness = PluginHarness::new()
            .config_override("database.url", url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(SeaOrmPlugin::new().migrate::<db::Migrator>(db::lock()))
            .plugin(plugin);
        let runtime = kxed::tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut running = harness.boot().await.unwrap();
            let accounts = running.require_state::<FlyAccounts>().unwrap();
            let admin = accounts.admin().unwrap();
            admin.create_tenant("acme", "Acme Corp").await.unwrap();
            let alice = create(&accounts, "alice").await;
            let bob = create(&accounts, "bob").await;
            let carol = create(&accounts, "carol").await;
            admin
                .add_member_in_tenant(alice.parse().unwrap(), "acme", "admin")
                .await
                .unwrap();
            admin
                .add_member_in_tenant(bob.parse().unwrap(), "acme", "member")
                .await
                .unwrap();
            let app = AppCtx::new(running.app_state());

            let error = app
                .call(invite_member, invite("acme", "carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::UNAUTHORIZED, Some("unauthorized"))
            );
            // 另一套用户体系里 subject 恰好是 alice 的 id，也不是这套账户的 alice。
            let stranger = acting(&app, "shop", &alice, "acme");
            let error = stranger
                .call(invite_member, invite("acme", "carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let member = acting(&app, "user", &bob, "acme");
            let error = member
                .call(invite_member, invite("acme", "carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let carol_in_acme = acting(&app, "user", &carol, "acme");
            let carol_viewer = carol_in_acme.viewer().unwrap();
            assert_eq!(accounts.member_role_of(&carol_viewer).await.unwrap(), None);

            // 路径里的租户不是 alice 管理的那一个：acme 的管理员不能往 globex 里加人。
            admin.create_tenant("globex", "Globex").await.unwrap();
            let manager = acting(&app, "user", &alice, "acme");
            let error = manager
                .call(invite_member, invite("globex", "carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let carol_in_globex = acting(&app, "user", &carol, "globex").viewer().unwrap();
            assert_eq!(
                accounts.member_role_of(&carol_in_globex).await.unwrap(),
                None
            );

            manager
                .call(invite_member, invite("acme", "carol", "member"))
                .await
                .unwrap();
            let role = accounts.member_role_of(&carol_viewer).await.unwrap();
            assert_eq!(role.as_deref(), Some("member"));
            running.shutdown().await.unwrap();
        });
    }
}
