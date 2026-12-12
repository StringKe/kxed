//! 通过应用注册的授权器核对运维、业务管理员与模拟目标的权限边界。

use super::{loader, runtime, PASSWORD};
use crate::build_app;
use crate::roles::{BusinessRoles, ADMIN, MEMBER, OPERATOR};
use crate::seed::{self, OPERATIONS};
use kxed::auth::{AuthContext, Authorizer, AuthzRequest, EntityUid, PrincipalUid};
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::{ActionTarget, ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::Viewer;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::TestApp;
use std::sync::Arc;

fn request(actor: i64, tenant: &str, action: &str) -> AuthzRequest {
    AuthzRequest::new(
        PrincipalUid::new("user", actor.to_string()).unwrap(),
        action,
    )
    .with_context(AuthContext::new().with_tenant(tenant))
}

async fn check(authorizer: &dyn Authorizer, request: AuthzRequest, expected: bool) {
    let decision = authorizer.inspect(&request).await.unwrap();
    assert_eq!(decision.is_allowed(), expected, "{request:?}");
}

#[test]
fn role_options_guard_create_and_change_without_restricting_the_default_resource() {
    let directory = tempfile::tempdir().unwrap();
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader(directory.path())).unwrap())
            .await
            .unwrap();
        let ctx = app.app();
        let accounts = ctx.fly_accounts().unwrap();
        let admin = accounts.admin().unwrap();
        seed::demo_accounts(admin, PASSWORD).await.unwrap();
        let alice = admin.require_user_id("alice").await.unwrap();
        let bob = admin.require_user_id("bob").await.unwrap();
        let carol = admin.require_user_id("carol").await.unwrap();
        let viewer = Viewer::authenticated(alice.to_string())
            .with_guard("user")
            .with_tenant("acme")
            .with_authorizer(Arc::clone(
                &*ctx.require_state::<Arc<dyn Authorizer>>().unwrap(),
            ));
        let free = accounts.members_resource().unwrap();
        let members = free.clone().with_role_options::<BusinessRoles>();
        let add = json!({"username": "carol", "role": OPERATOR});
        let target = ActionTarget::Record(bob);
        let change = json!({"role": "editor"});
        let rejected = [
            members.create(&viewer, &add).await.unwrap_err(),
            members
                .run_action(&viewer, "change_role", &target, &change)
                .await
                .unwrap_err(),
        ];
        for error in rejected {
            assert_eq!(error.kind(), ResourceErrorKind::Invalid);
            assert_eq!(error.field(), Some("role"));
        }
        assert_eq!(
            admin.find_role_in_tenant(carol, "acme").await.unwrap(),
            None
        );
        assert_eq!(
            admin
                .find_role_in_tenant(bob, "acme")
                .await
                .unwrap()
                .as_deref(),
            Some(MEMBER)
        );
        let valid = json!({"username": "carol", "role": MEMBER});
        assert_eq!(members.create(&viewer, &valid).await.unwrap(), carol);
        free.run_action(&viewer, "change_role", &target, &change)
            .await
            .unwrap();
        assert_eq!(
            admin
                .find_role_in_tenant(bob, "acme")
                .await
                .unwrap()
                .as_deref(),
            Some("editor")
        );
        app.shutdown().await.unwrap();
    });
}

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
        let olivia = admin.require_user_id("olivia").await.unwrap();
        let alice = admin.require_user_id("alice").await.unwrap();
        let bob = admin.require_user_id("bob").await.unwrap();
        let auth = ctx.require_state::<Arc<dyn Authorizer>>().unwrap();
        let auth = auth.as_ref().as_ref();
        let act_as = |actor, tenant: &str, target: i64| {
            request(actor, tenant, "Auth::Action::\"Impersonate\"").with_resource(
                EntityUid::new("user", target.to_string()).unwrap(),
                Default::default(),
            )
        };
        check(auth, act_as(olivia, OPERATIONS, alice), true).await;
        check(auth, act_as(olivia, OPERATIONS, bob), true).await;
        check(auth, act_as(olivia, OPERATIONS, olivia), false).await;
        check(auth, act_as(olivia, OPERATIONS, oscar), false).await;
        check(auth, act_as(alice, "acme", bob), false).await;
        check(auth, act_as(bob, "acme", alice), false).await;
        let mut nested = act_as(olivia, OPERATIONS, bob);
        nested.context.impersonator = Some(PrincipalUid::new("user", oscar.to_string()).unwrap());
        check(auth, nested, false).await;
        admin
            .add_member_in_tenant(bob, OPERATIONS, MEMBER)
            .await
            .unwrap();
        check(auth, act_as(olivia, OPERATIONS, bob), false).await;
        app.shutdown().await.unwrap();
    });
}

#[test]
fn management_follows_the_current_membership_and_only_the_declared_actions() {
    let directory = tempfile::tempdir().unwrap();
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader(directory.path())).unwrap())
            .await
            .unwrap();
        let ctx = app.app();
        let accounts = ctx.fly_accounts().unwrap();
        let admin = accounts.admin().unwrap();
        seed::demo_accounts(admin, PASSWORD).await.unwrap();
        let olivia = admin.require_user_id("olivia").await.unwrap();
        let alice = admin.require_user_id("alice").await.unwrap();
        let bob = admin.require_user_id("bob").await.unwrap();
        admin
            .add_member_in_tenant(olivia, "acme", OPERATOR)
            .await
            .unwrap();
        admin
            .add_member_in_tenant(alice, OPERATIONS, ADMIN)
            .await
            .unwrap();
        let auth = ctx.require_state::<Arc<dyn Authorizer>>().unwrap();
        let auth = auth.as_ref().as_ref();
        for action in [
            "Account::Action::ManageUsers",
            "Account::Action::ManageTenants",
            "Ops::Action::ManageQueues",
            "Ops::Action::ManageDeadLetters",
            "Ops::Action::\"ManageOps\"",
            "Settings::Action::\"ManageSettings\"",
        ] {
            check(auth, request(olivia, OPERATIONS, action), true).await;
            check(auth, request(olivia, "acme", action), false).await;
            check(auth, request(alice, OPERATIONS, action), false).await;
            check(auth, request(alice, "acme", action), false).await;
            check(auth, request(bob, "acme", action), false).await;
            let mut restricted = request(olivia, OPERATIONS, action);
            restricted.context = restricted.context.with_restricted_token(["orders:read"]);
            check(auth, restricted, false).await;
        }
        let members = "Account::Action::ManageMembers";
        check(auth, request(alice, "acme", members), true).await;
        check(auth, request(alice, "globex", members), false).await;
        check(auth, request(alice, OPERATIONS, members), false).await;
        check(auth, request(bob, "acme", members), false).await;
        check(auth, request(olivia, OPERATIONS, members), false).await;
        check(
            auth,
            request(olivia, OPERATIONS, "Ops::Action::\"ManageCron\""),
            false,
        )
        .await;
        admin
            .remove_member_in_tenant(olivia, OPERATIONS)
            .await
            .unwrap();
        check(
            auth,
            request(olivia, OPERATIONS, "Account::Action::ManageUsers"),
            false,
        )
        .await;
        app.shutdown().await.unwrap();
    });
}
