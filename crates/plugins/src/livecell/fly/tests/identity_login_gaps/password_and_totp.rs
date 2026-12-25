//! 缺口 2 回归：区分「需要两步验证」「需要改密」「两样都要」，改密前禁止进后台。

use super::{
    NEW_PASSWORD, PASSWORD, boot_fly_with_identity, enroll_totp, get_admin_html, seed_staff,
    staff_config, test_keyring,
};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::livecell::fly::tests::support::Browser;
use kxed_core::http::StatusCode;
use std::sync::Arc;

#[tokio::test]
async fn gap2_must_change_password_and_totp_follow_distinct_pages_and_block_admin() {
    let store = Arc::new(MemoryIdentityStore::new());
    let handle = IdentityHandle::new(
        IdentityService::new(store, staff_config(false), test_keyring()).unwrap(),
    );
    let _only_pwd = seed_staff(&handle, "only_pwd", true).await;
    let only_totp = seed_staff(&handle, "only_totp", false).await;
    let only_totp_secret = enroll_totp(&handle, only_totp.id, "only_totp").await;
    let both = seed_staff(&handle, "both_user", true).await;
    let both_secret = enroll_totp(&handle, both.id, "both_user").await;

    let (mut running, mut b1) = boot_fly_with_identity(handle).await;

    // 情形 A：仅需改密、无 TOTP -> 进 /account/password/setup，改密前拦截 /admin，改密后进 /admin/home。
    let p1 = b1.get("/account/login").await;
    let r1 = b1
        .post(
            "/account/login",
            &p1.csrf(),
            &[("username", "only_pwd"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(r1.status, StatusCode::SEE_OTHER);
    assert_eq!(r1.location.as_deref(), Some("/account/password/setup"));
    let (blocked_status, blocked_loc) = get_admin_html(&b1).await;
    assert_eq!(blocked_status, StatusCode::SEE_OTHER);
    assert_eq!(blocked_loc.as_deref(), Some("/account/password/setup"));
    let setup = b1.get("/account/password/setup").await;
    assert_eq!(setup.status, StatusCode::OK);
    let done = b1
        .post(
            "/account/password/setup",
            &setup.csrf(),
            &[
                ("password", NEW_PASSWORD),
                ("password_confirmation", NEW_PASSWORD),
            ],
        )
        .await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location.as_deref(), Some("/admin/home"));
    let (ok_status, _) = get_admin_html(&b1).await;
    assert_eq!(ok_status, StatusCode::OK);

    // 情形 B：仅有 TOTP、不需改密 -> 进 /account/challenge，验证通过直接进 /admin。
    let mut b2 = Browser {
        router: b1.router.clone(),
        cookie: None,
    };
    let p2 = b2.get("/account/login").await;
    let r2 = b2
        .post(
            "/account/login",
            &p2.csrf(),
            &[("username", "only_totp"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(r2.location.as_deref(), Some("/account/challenge"));
    let c2 = b2.get("/account/challenge").await;
    let step = time::OffsetDateTime::now_utc().unix_timestamp() / 30;
    let v2 = b2
        .post(
            "/account/challenge",
            &c2.csrf(),
            &[("code", &only_totp_secret.code(step))],
        )
        .await;
    assert_eq!(v2.location.as_deref(), Some("/admin"));

    // 情形 C：两样都要 -> 先 /account/challenge，过完进 /account/password/setup，改密前拦截 /admin。
    let mut b3 = Browser {
        router: b1.router.clone(),
        cookie: None,
    };
    let p3 = b3.get("/account/login").await;
    let r3 = b3
        .post(
            "/account/login",
            &p3.csrf(),
            &[("username", "both_user"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(r3.location.as_deref(), Some("/account/challenge"));
    let c3 = b3.get("/account/challenge").await;
    let v3 = b3
        .post(
            "/account/challenge",
            &c3.csrf(),
            &[("code", &both_secret.code(step))],
        )
        .await;
    assert_eq!(v3.location.as_deref(), Some("/account/password/setup"));
    let (both_blocked, both_loc) = get_admin_html(&b3).await;
    assert_eq!(both_blocked, StatusCode::SEE_OTHER);
    assert_eq!(both_loc.as_deref(), Some("/account/password/setup"));
    let setup3 = b3.get("/account/password/setup").await;
    let done3 = b3
        .post(
            "/account/password/setup",
            &setup3.csrf(),
            &[
                ("password", NEW_PASSWORD),
                ("password_confirmation", NEW_PASSWORD),
            ],
        )
        .await;
    assert_eq!(done3.location.as_deref(), Some("/admin/home"));
    running.shutdown().await.unwrap();
}
