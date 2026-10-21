//! 代登录者写入的 HTTP 接口：租户管理员把已有账户按用户名加进 `{tenant}`。调用者取自参数 `RequestViewer`，
//! 不收请求里传来的调用者 id；`admin_for` 按成员页同一组上限判定，越权是 403 `fly_account_denied`，什么都不写。

use kxed::plugins::livecell::{FlyAccounts, RequestViewer, Viewer};
use kxed::prelude::*;

pub const ROUTE: &str = "/api/t/{tenant}/invite";

#[derive(Deserialize)]
pub struct Invite {
    pub username: String,
    pub role: String,
}

/// 未登录 401 `unauthorized`；viewer 不属于账户 guard、凭据是收窄了 abilities 的 token、邀请者不是这个租户的管理员或给的角色高于他自己时 403 `fly_account_denied`；
/// 用户名不存在 404，角色不在 `Roles` 里 422 `fly_invalid_role`。
pub async fn invite(
    ctx: AppCtx,
    viewer: RequestViewer,
    Path(tenant): Path<String>,
    Json(invite): Json<Invite>,
) -> Result<StatusCode, AppErr> {
    let accounts = ctx.fly_accounts()?;
    add_member(&accounts, &viewer, &tenant, &invite).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn add_member(
    accounts: &FlyAccounts,
    viewer: &Viewer,
    tenant: &str,
    invite: &Invite,
) -> Result<(), AppErr> {
    let admin = accounts.admin_for(accounts.actor_of(viewer).await?)?;
    let user = admin.require_user_id(&invite.username).await?;
    admin.add_member(user, tenant, &invite.role).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{add_member, Invite};
    use crate::db;
    use crate::roles::Roles;
    use kxed::plugins::livecell::fly::account::NewAccount;
    use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, Viewer};
    use kxed::plugins::seaorm::SeaOrmPlugin;
    use kxed::prelude::*;
    use kxed::testing::PluginHarness;

    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const PASSWORD: &str = "invite-test-password";

    fn invite(username: &str, role: &str) -> Invite {
        Invite {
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

    fn signed_in(subject: &str, guard: &str) -> Viewer {
        Viewer::authenticated(subject.to_owned())
            .with_guard(guard)
            .with_tenant("acme")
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
        let plugin = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders").unwrap();
        let harness = PluginHarness::new()
            .config_override("database.url", url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(SeaOrmPlugin::new().migrate::<db::Migrator>(db::lock()))
            .plugin(plugin.with_roles::<Roles>());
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
                .add_member(alice.parse().unwrap(), "acme", "admin")
                .await
                .unwrap();
            admin
                .add_member(bob.parse().unwrap(), "acme", "member")
                .await
                .unwrap();

            let anonymous = Viewer::anonymous().with_guard("user");
            let error = add_member(&accounts, &anonymous, "acme", &invite("carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::UNAUTHORIZED, Some("unauthorized"))
            );
            // 另一套用户体系里 subject 恰好是 alice 的 id，也不是这套账户的 alice。
            let stranger = signed_in(&alice, "shop");
            let error = add_member(&accounts, &stranger, "acme", &invite("carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let member = signed_in(&bob, "user");
            let error = add_member(&accounts, &member, "acme", &invite("carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let carol_viewer = signed_in(&carol, "user");
            assert_eq!(accounts.member_role_of(&carol_viewer).await.unwrap(), None);

            // 路径里的租户不是 alice 管理的那一个：acme 的管理员不能往 globex 里加人。
            admin.create_tenant("globex", "Globex").await.unwrap();
            let manager = signed_in(&alice, "user");
            let error = add_member(&accounts, &manager, "globex", &invite("carol", "member"))
                .await
                .unwrap_err();
            assert_eq!(
                code(&error),
                (StatusCode::FORBIDDEN, Some("fly_account_denied"))
            );
            let carol_in_globex = signed_in(&carol, "user").with_tenant("globex");
            assert_eq!(
                accounts.member_role_of(&carol_in_globex).await.unwrap(),
                None
            );

            add_member(&accounts, &manager, "acme", &invite("carol", "member"))
                .await
                .unwrap();
            let role = accounts.member_role_of(&carol_viewer).await.unwrap();
            assert_eq!(role.as_deref(), Some("member"));
            running.shutdown().await.unwrap();
        });
    }
}
