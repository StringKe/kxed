//! 「以此用户身份」的 Policy：运维租户的 operator 能模拟业务租户的成员，不能模拟自己与另一个运维；不是运维的人一律拒绝。

use super::{loader, runtime, PASSWORD};
use crate::build_app;
use crate::impersonation::Impersonation;
use crate::roles::OPERATOR;
use crate::seed::{self, OPERATIONS};
use kxed::identity::Identity;
use kxed::plugins::auth::AuthPrincipal;
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[test]
fn only_an_operator_acts_as_a_business_member() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let ctx = app.app().clone();
        let accounts = ctx.fly_accounts().unwrap();
        let admin = accounts.admin().unwrap();
        seed::demo_accounts(admin, PASSWORD).await.unwrap();
        let oscar = NewAccount {
            username: "oscar",
            display_name: "Oscar",
            password: PASSWORD,
        };
        let oscar = admin.create_user(oscar).await.unwrap();
        admin
            .add_member_in_tenant(oscar, OPERATIONS, OPERATOR)
            .await
            .unwrap();
        let olivia = admin.require_user_id("olivia").await.unwrap().to_string();
        let alice = admin.require_user_id("alice").await.unwrap().to_string();
        let policy = Impersonation::default();
        policy.install(accounts.clone());

        let guard = ctx.fly_two_factor().unwrap().guard().clone();
        let who = |subject: &str, tenant: &str| {
            Identity::new(guard.clone(), subject, "session")
                .and_then(|identity| identity.with_tenant(tenant))
                .unwrap()
        };
        let operator = Grants::roles_only([OPERATOR]).unwrap();
        let member = Grants::roles_only(["admin"]).unwrap();
        let oscar = oscar.to_string();
        let cases = [
            (
                &olivia,
                OPERATIONS,
                &operator,
                "impersonate",
                &alice,
                Decision::Allow,
            ),
            (
                &olivia,
                OPERATIONS,
                &operator,
                "impersonate",
                &olivia,
                Decision::Deny,
            ),
            (
                &olivia,
                OPERATIONS,
                &operator,
                "impersonate",
                &oscar,
                Decision::Deny,
            ),
            (
                &olivia,
                OPERATIONS,
                &operator,
                "edit",
                &alice,
                Decision::Deny,
            ),
            (
                &alice,
                "acme",
                &member,
                "impersonate",
                &olivia,
                Decision::Deny,
            ),
        ];
        for (subject, tenant, grants, action, target, expected) in cases {
            let target = AuthPrincipal::new(target.as_str());
            let identity = who(subject, tenant);
            let decision = policy.check(&identity, grants, action, &target).await;
            assert_eq!(decision, expected, "{subject} {action} {}", target.subject);
        }
        app.shutdown().await.unwrap();
    });
}
