//! `confirm_password` 的结局：正确密码签出的确认 token 被 `require_recent_auth` 的判定接受，错误密码 422 并计入确认额度，
//! 账户停用或删除后 401；身份既可以是 `&Identity`，也可以是 `ctx.require_identity()` 返回的 `Arc`。

use super::{accounts, password, refused, unique};
use crate::{AppCtxAuth, AuthSessions, LoginOptions, PASSWORD_CONFIRMATION_QUOTA};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{ExposeSecret, Identity, SecretString};
use std::sync::Arc;
use std::time::Duration;

const MAX_AGE: Duration = Duration::from_secs(900);

async fn signed_in(running: &RunningPluginHarness, name: &str) -> Arc<Identity> {
    let auth = running.require_state::<AuthSessions>().unwrap();
    let principal = accounts(running).register(name, password()).await.unwrap();
    let issued = auth
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    Arc::new(identity)
}

pub(super) async fn contract(running: &RunningPluginHarness) {
    let accounts = accounts(running);
    let recent = running.app().recent_auth().unwrap();
    let identity = signed_in(running, &unique("kate")).await;

    let token = accounts
        .confirm_password(&identity, password())
        .await
        .unwrap();
    recent.check(&identity, Some(&token), MAX_AGE).unwrap();
    let plain: &Identity = &identity;
    assert!(accounts.confirm_password(plain, password()).await.is_ok());

    for _ in 0..PASSWORD_CONFIRMATION_QUOTA.burst() {
        let wrong = SecretString::from("wrong horse battery");
        assert_eq!(
            refused(accounts.confirm_password(&identity, wrong).await),
            (422, "password_invalid".to_owned())
        );
    }
    assert_eq!(
        refused(accounts.confirm_password(&identity, password()).await),
        (429, "rate_limited".to_owned()),
        "wrong passwords count against the confirmation quota"
    );

    let other = signed_in(running, &unique("liam")).await;
    assert!(accounts.set_disabled(other.subject(), true).await.unwrap());
    assert_eq!(
        refused(accounts.confirm_password(&other, password()).await).0,
        401,
        "a disabled account cannot confirm"
    );
    assert!(accounts.set_disabled(other.subject(), false).await.unwrap());
    assert!(accounts.delete(other.subject()).await.unwrap());
    assert_eq!(
        refused(accounts.confirm_password(&other, password()).await).0,
        401,
        "a deleted account cannot confirm"
    );
}
