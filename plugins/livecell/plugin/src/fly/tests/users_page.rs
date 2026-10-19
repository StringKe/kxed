//! 经 `FlyAccounts::users_resource` 取得的用户管理页在删除提交后立即撤销被删账户的全部认证记录，与 `fly user delete` 相同；
//! 运维角色与应用的租户角色同名时页面建不出来，`with_panels` 回调以这个错误结束启动。

use super::commands::{booted, scratch, signed_in, PASSWORD};
use crate::{FlyAccounts, UsersResourceError};
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::{Operators, OperatorsError, TenantRole, TenantRoles};
use kxed_livecell_fly::{ActionTarget, ResourceContract};
use kxed_plugin_auth::AppCtxAuth;
use serde_json::json;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

const OPERATORS: Operators<'static> = Operators {
    tenant: "ops",
    roles: &["operator"],
};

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
    admin.add_member(operator, "ops", "operator").await.unwrap();
    let guard = sessions.sessions(&olivia).await.unwrap()[0].guard.clone();
    let viewer = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("ops");
    let erin = signed_in(&ctx, &accounts, "erin").await;
    let target = ActionTarget::Record(erin.parse::<i64>().unwrap());

    let page = accounts.users_resource::<Roles>(OPERATORS).unwrap();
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
    assert_eq!(admin.user_id("erin").await.unwrap(), None);
    assert_eq!(sessions.sessions(&olivia).await.unwrap().len(), 1);

    let shared = Operators {
        tenant: "ops",
        roles: &["admin"],
    };
    let refused = accounts.users_resource::<Roles>(shared).err();
    let expected = OperatorsError::TenantRole("admin".to_owned());
    assert!(
        matches!(&refused, Some(UsersResourceError::Operators(error)) if *error == expected),
        "{refused:?}"
    );

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
