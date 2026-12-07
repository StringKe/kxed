//! 经 `FlyAccounts::users_resource` 取得的用户管理页在删除提交后立即撤销被删账户的全部认证记录，与 `fly user delete` 相同；撤销失败时删除照样成立，被删账户的认证记录在下一次校验时失效。
//! 两页读 `with_roles` 与 `with_operators` 的登记，没有登记、`R` 与登记的角色不同或运维角色与租户角色同名时页面建不出来，`with_panels` 回调以这个错误结束启动。

use super::commands::{booted, scratch, signed_in, PASSWORD};
use crate::auth::{AppCtxAuth, LoginOptions, LoginStep};
use crate::livecell::{AppCtxLivecell, FlyAccountResourceError, FlyAccounts};
use kxed_core::{ExposeSecret, SecretString};
use kxed_livecell::fly::account::{NewAccount, Operators, OperatorsError, TenantRole, TenantRoles};
use kxed_livecell::fly::{ActionTarget, PanelAccess, ResourceContract};
use kxed_livecell::{Text, Viewer};
use serde_json::json;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

struct Other;

impl TenantRoles for Other {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("owner")];
}

fn operators() -> Operators {
    Operators::in_tenant("ops", ["operator"])
}

/// 运行中的账户句柄加上登记：克隆共享 service 与认证状态。
fn registered(accounts: &FlyAccounts, operators: Operators) -> FlyAccounts {
    accounts
        .clone()
        .with_roles::<Roles>()
        .with_operators(operators)
}

#[tokio::test]
async fn deleting_from_the_users_page_revokes_the_sessions_at_once() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let sessions = ctx.auth_sessions().unwrap();

    let olivia = signed_in(&ctx, &accounts, "olivia").await;
    let operator: i64 = olivia.parse().unwrap();
    admin
        .add_member_in_tenant(operator, "ops", "operator")
        .await
        .unwrap();
    let guard = sessions.sessions(&olivia).await.unwrap()[0].guard.clone();
    let viewer = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("ops");
    let erin = signed_in(&ctx, &accounts, "erin").await;
    let target = ActionTarget::Record(erin.parse::<i64>().unwrap());

    let page = registered(&accounts, operators())
        .users_resource::<Roles>()
        .unwrap();
    let wrong = json!({"current_password": "not the password"});
    assert!(page
        .run_action(&viewer, "delete", &target, &wrong)
        .await
        .is_err());
    assert_eq!(sessions.sessions(&erin).await.unwrap().len(), 1);
    let confirmed = json!({"current_password": PASSWORD});
    page.run_action(&viewer, "delete", &target, &confirmed)
        .await
        .unwrap();
    assert!(sessions.sessions(&erin).await.unwrap().is_empty());
    assert_eq!(admin.find_user_id("erin").await.unwrap(), None);
    assert_eq!(sessions.sessions(&olivia).await.unwrap().len(), 1);

    let unregistered = accounts.users_resource::<Roles>().err();
    assert!(
        matches!(
            unregistered,
            Some(FlyAccountResourceError::RolesNotRegistered)
        ),
        "{unregistered:?}"
    );
    let roles_only = FlyAccounts::clone(&accounts).with_roles::<Roles>();
    let unopened = roles_only.users_resource::<Roles>();
    assert!(
        matches!(
            unopened.err(),
            Some(FlyAccountResourceError::OperatorsNotRegistered)
        ),
        "the users page needs with_operators"
    );
    let other = registered(&accounts, operators())
        .users_resource::<Other>()
        .err();
    assert!(
        matches!(other, Some(FlyAccountResourceError::RolesMismatch)),
        "{other:?}"
    );
    let shared = Operators::in_tenant("ops", ["admin"]);
    let refused = registered(&accounts, shared)
        .users_resource::<Roles>()
        .err();
    let expected = OperatorsError::TenantRole("admin".to_owned());
    assert!(
        matches!(&refused, Some(FlyAccountResourceError::Operators(error)) if *error == expected),
        "{refused:?}"
    );

    // 成员页与命令按同一份清单判定管理员：没有登记或 `R` 不是登记的那一个时同样建不出来。
    let members = accounts.members_resource::<Roles>().err();
    assert!(
        matches!(members, Some(FlyAccountResourceError::RolesNotRegistered)),
        "{members:?}"
    );
    let members = registered(&accounts, operators())
        .members_resource::<Other>()
        .err();
    assert!(
        matches!(members, Some(FlyAccountResourceError::RolesMismatch)),
        "{members:?}"
    );
    let registered_page = registered(&accounts, operators()).members_resource::<Roles>();
    assert!(registered_page.is_ok());

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

struct Labelled;

impl TenantRoles for Labelled {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("admin").label(Text::literal("Administrator")),
        TenantRole::new("member"),
    ];
}

/// 菜单头上角色的称呼来自 `with_roles` 的 `TenantRole::label` 与 `Operators::label`，两处都没登记时为 `None`，菜单写存下的名字。
#[tokio::test]
async fn role_labels_come_from_the_tenant_roles_and_the_operators() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let operators = operators().label("operator", Text::literal("Operator"));
    let labelled = FlyAccounts::clone(&accounts)
        .with_roles::<Labelled>()
        .with_operators(operators);
    let label = |role| PanelAccess::role_label(&labelled, role);
    assert_eq!(label("admin"), Some(Text::literal("Administrator")));
    assert_eq!(label("operator"), Some(Text::literal("Operator")));
    assert_eq!((label("member"), label("legacy")), (None, None));
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 撤销失败（这里是认证状态已卸下）只记 warn：账户照样删除，留下的认证记录在下一次校验时被 validator 拒绝。
#[tokio::test]
async fn a_failed_revocation_still_deletes_and_the_next_check_signs_out() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let sessions = ctx.auth_sessions().unwrap();

    let olivia = signed_in(&ctx, &accounts, "olivia").await;
    let operator: i64 = olivia.parse().unwrap();
    admin
        .add_member_in_tenant(operator, "ops", "operator")
        .await
        .unwrap();
    let guard = sessions.sessions(&olivia).await.unwrap()[0].guard.clone();
    let viewer = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("ops");
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    let erin = admin.create_user(account).await.unwrap();
    admin
        .add_member_in_tenant(erin, "acme", "member")
        .await
        .unwrap();
    let login = ctx.fly_two_factor().unwrap();
    let login = login.login("erin", SecretString::from(PASSWORD), Some("acme"));
    let Ok(LoginStep::Authenticated(principal)) = login.await else {
        panic!("erin signs in with the password alone");
    };
    let issued = sessions
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    let token = issued.token.expose_secret();
    sessions.authenticate_token(token).await.unwrap();

    let page = registered(&accounts, operators())
        .users_resource::<Roles>()
        .unwrap();
    accounts.uninstall().unwrap();
    let confirmed = json!({"current_password": PASSWORD});
    let target = ActionTarget::Record(erin);
    page.run_action(&viewer, "delete", &target, &confirmed)
        .await
        .unwrap();
    assert_eq!(admin.find_by_id(erin).await.unwrap(), None);
    assert!(sessions.authenticate_token(token).await.is_err());

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 管理员在用户管理页执行 `revoke_sessions` 可强制撤销目标用户的全部活跃会话，且不删除账户、不影响管理员自身会话。
#[tokio::test]
async fn revoking_sessions_from_the_users_page_signs_out_target_without_deleting_user() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let sessions = ctx.auth_sessions().unwrap();

    let olivia = signed_in(&ctx, &accounts, "olivia").await;
    let operator: i64 = olivia.parse().unwrap();
    admin
        .add_member_in_tenant(operator, "ops", "operator")
        .await
        .unwrap();
    let guard = sessions.sessions(&olivia).await.unwrap()[0].guard.clone();
    let viewer = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("ops");
    let erin = signed_in(&ctx, &accounts, "erin").await;
    let erin_id: i64 = erin.parse().unwrap();
    let target = ActionTarget::Record(erin_id);

    let page = registered(&accounts, operators())
        .users_resource::<Roles>()
        .unwrap();
    assert!(page
        .authorize_action(&viewer, "revoke_sessions", Some(&erin_id))
        .await
        .unwrap());
    assert!(!page
        .authorize_action(&viewer, "revoke_sessions", Some(&operator))
        .await
        .unwrap());

    let wrong = json!({"current_password": "not the password"});
    assert!(page
        .run_action(&viewer, "revoke_sessions", &target, &wrong)
        .await
        .is_err());
    assert_eq!(sessions.sessions(&erin).await.unwrap().len(), 1);

    let confirmed = json!({"current_password": PASSWORD});
    page.run_action(&viewer, "revoke_sessions", &target, &confirmed)
        .await
        .unwrap();
    assert!(sessions.sessions(&erin).await.unwrap().is_empty());
    assert!(admin.find_user_id("erin").await.unwrap().is_some());
    assert_eq!(sessions.sessions(&olivia).await.unwrap().len(), 1);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
