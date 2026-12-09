//! 「以此用户身份」的运维身份辅助判定：运维租户成员识别为 operator，业务租户成员不识别为 operator。

use super::{loader, runtime, PASSWORD};
use crate::build_app;
use crate::impersonation::Impersonation;
use crate::roles::OPERATOR;
use crate::seed::{self, OPERATIONS};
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
        let oscar = oscar.to_string();
        let policy = Impersonation::default();
        policy.install(accounts.clone());

        assert!(policy.is_operator(&olivia).await.unwrap());
        assert!(policy.is_operator(&oscar).await.unwrap());
        assert!(!policy.is_operator(&alice).await.unwrap());
        app.shutdown().await.unwrap();
    });
}
