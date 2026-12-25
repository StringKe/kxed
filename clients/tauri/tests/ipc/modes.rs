//! 纯本机、纯远程与混合三种配置下同一组调用：query、mutation、mutation 流与 subscription。

use crate::support::{
    Local, Probe, call, code, desktop, keychain, kinds, remote, remote_probed, stream, until,
};
use kxed_core::ExposeSecret;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_only_process_runs_everything_in_place() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    assert_eq!(
        call(&desktop, "test.local.ping", Value::Null).await,
        Ok(json!("pong"))
    );
    let anonymous = call(&desktop, "test.whoami", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(code(&anonymous), (401, "unauthorized"));
    let hidden = call(&desktop, "test.local.internal", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(
        code(&hidden),
        (404, "not_found"),
        "internal procedures are not reachable over IPC"
    );
    let frames = Arc::new(Mutex::new(Vec::new()));
    stream(&desktop, "test.local.count", "count", &frames)
        .await
        .unwrap();
    assert_eq!(
        kinds(&frames),
        ["error"],
        "the mutation stream needs an identity"
    );
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remote_only_process_forwards_every_name_with_the_keychain_token() {
    let (mut far, address) = remote(false).await;
    let mut near = Local::remote_only(&address).boot().await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    let signed = call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    assert_eq!(
        signed,
        json!({ "subject": "ann" }),
        "the token never reaches the page"
    );
    assert_eq!(keychain.load().unwrap().unwrap().expose_secret(), "ann");
    assert_eq!(
        call(&desktop, "test.local.whoami", Value::Null).await,
        Ok(json!("ann"))
    );
    let frames = Arc::new(Mutex::new(Vec::new()));
    stream(&desktop, "test.ticks", "ticks", &frames)
        .await
        .unwrap();
    assert_eq!(kinds(&frames), ["item", "item", "item", "done"]);
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mixed_process_splits_by_prefix_and_trusts_only_its_own_credential() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local::mixed(&address).boot().await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    let before = call(&desktop, "test.local.whoami", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(code(&before).0, 401);

    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    assert_eq!(
        call(&desktop, "test.whoami", Value::Null).await,
        Ok(json!("ann"))
    );
    assert_eq!(
        call(&desktop, "test.local.whoami", Value::Null).await,
        Ok(json!("ann"))
    );
    let noted = call(
        &desktop,
        "test.local.note",
        json!({ "text": "hi", "subject": "mallory", "tenant": "other" }),
    )
    .await
    .unwrap();
    assert_eq!(
        noted,
        json!({ "text": "hi", "subject": "ann", "tenant": null })
    );

    let counted = Arc::new(Mutex::new(Vec::new()));
    stream(&desktop, "test.local.count", "count", &counted)
        .await
        .unwrap();
    assert_eq!(kinds(&counted), ["item", "item", "item", "done"]);
    let ticks = Arc::new(Mutex::new(Vec::new()));
    stream(&desktop, "test.ticks", "ticks", &ticks)
        .await
        .unwrap();
    assert_eq!(kinds(&ticks), ["item", "item", "item", "done"]);

    let revoked = probe.logouts();
    assert_eq!(
        call(&desktop, "test.logout", Value::Null).await,
        Ok(Value::Null)
    );
    assert_eq!(
        probe.logouts(),
        revoked + 1,
        "sign-out revokes on the remote first"
    );
    assert!(keychain.load().unwrap().is_none());
    assert_eq!(
        code(
            &call(&desktop, "test.local.whoami", Value::Null)
                .await
                .unwrap_err()
        )
        .0,
        401
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_untrusted_guard_is_a_500_instead_of_empty_grants() {
    let (mut far, address) = remote(true).await;
    let mut near = Local {
        trust: false,
        ..Local::mixed(&address)
    }
    .boot()
    .await;
    let desktop = desktop(&near, &keychain());
    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    let refused = call(&desktop, "test.local.whoami", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(
        code(&refused),
        (500, kxed_tauri::AUTHORIZATION_GUARD_NOT_REGISTERED)
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_name_the_remote_also_serves_fails_the_sign_in() {
    let (mut far, address) = remote(false).await;
    let mut near = Local::mixed(&address).boot().await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    let conflict = call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap_err();
    assert_eq!(code(&conflict), (500, "rpc_placement_conflict"));
    assert!(
        conflict["message"]
            .as_str()
            .unwrap()
            .contains("`test.local.whoami` runs locally"),
        "{conflict}"
    );
    assert!(
        keychain.load().unwrap().is_none(),
        "a rejected placement leaves no token behind"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unreachable_remote_fails_at_once_with_offline() {
    let mut near = Local::mixed("http://127.0.0.1:1").boot().await;
    let desktop = desktop(&near, &keychain());
    let offline = call(&desktop, "test.whoami", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(code(&offline), (503, "unavailable"));
    assert_eq!(
        call(&desktop, "test.local.ping", Value::Null).await,
        Ok(json!("pong")),
        "local procedures keep working offline"
    );
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_snapshot_expires_after_the_idle_timeout_and_public_procedures_still_run() {
    let (mut far, address) = remote(true).await;
    let mut near = Local {
        idle: Some(std::time::Duration::from_millis(1)),
        ..Local::mixed(&address)
    }
    .boot()
    .await;
    let desktop = desktop(&near, &keychain());
    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    until(async || {
        call(&desktop, "test.local.whoami", Value::Null)
            .await
            .err()
            .is_some_and(|error| code(&error) == (401, "authentication_expired"))
    })
    .await;
    assert_eq!(
        call(&desktop, "test.local.ping", Value::Null).await,
        Ok(json!("pong")),
        "public procedures need no snapshot"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_token_is_restored_from_the_keychain() {
    let (mut far, address) = remote(true).await;
    let mut near = Local::mixed(&address).boot().await;
    let keychain = keychain();
    keychain.save("bob").unwrap();
    let desktop = desktop(&near, &keychain);
    desktop.restore().await.unwrap();
    assert_eq!(
        call(&desktop, "test.local.whoami", Value::Null).await,
        Ok(json!("bob"))
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

/// sd 窗口的地址：纯远程直接是 `rpc.remote`，混合与纯本机加载嵌入的 loopback（`None`）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_remote_only_process_sends_sd_pages_to_the_remote() {
    let (mut far, address) = remote(false).await;
    let mut remote_only = Local::remote_only(&format!("{address}/")).boot().await;
    assert_eq!(
        desktop(&remote_only, &keychain()).remote_page(),
        Some(address.clone())
    );
    remote_only.shutdown().await.unwrap();
    let mut mixed = Local::mixed(&address).boot().await;
    assert_eq!(desktop(&mixed, &keychain()).remote_page(), None);
    mixed.shutdown().await.unwrap();
    let mut local = Local::only().boot().await;
    assert_eq!(desktop(&local, &keychain()).remote_page(), None);
    local.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}
