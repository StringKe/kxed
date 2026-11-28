//! 远程登录态的生命周期：快照复查、远程 401 清登录、网络错误保留快照、离线启动后补做冲突校验、钥匙串不可用时登录失败。

use crate::network::Link;
use crate::support::{
    call, code, desktop, expired, keychain, remote, remote_probed, sign_in, until, whoami, Local,
    Probe,
};
use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use kxed_tauri::{rejection, Desktop, Keychain};
use serde_json::{json, Value};
use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 足够长，登录后立刻发生的调用不会碰上到期；到期用例靠 `until` 等它自然发生。
const IDLE: Duration = Duration::from_secs(1);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_successful_recheck_renews_the_snapshot_expiry() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local {
        idle: Some(IDLE),
        ..Local::mixed(&address)
    }
    .boot()
    .await;
    let desktop = desktop(&near, &keychain());
    sign_in(&desktop, "ann").await;
    until(async || expired(&desktop).await).await;

    let before = probe.currents();
    desktop.recheck().await.unwrap();
    assert_eq!(probe.currents(), before + 1);
    assert_eq!(whoami(&desktop).await, Ok(json!("ann")));
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remote_401_on_a_forwarded_call_clears_the_sign_in() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local::mixed(&address).boot().await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    sign_in(&desktop, "ann").await;
    assert_eq!(whoami(&desktop).await, Ok(json!("ann")));

    probe.revoked.store(true, Ordering::SeqCst);
    let refused = call(&desktop, "test.whoami", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(code(&refused).0, 401);
    assert!(keychain.load().unwrap().is_none(), "the token is deleted");
    assert_eq!(
        code(&whoami(&desktop).await.unwrap_err()).0,
        401,
        "the local snapshot is gone although it had not expired"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remote_401_on_a_recheck_clears_the_sign_in() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local::mixed(&address).boot().await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    sign_in(&desktop, "ann").await;

    probe.revoked.store(true, Ordering::SeqCst);
    let refused = rejection(desktop.recheck().await.unwrap_err());
    assert_eq!(code(&refused).0, 401);
    assert!(keychain.load().unwrap().is_none());
    assert_eq!(code(&whoami(&desktop).await.unwrap_err()).0, 401);
    let polls = probe.currents();
    desktop.recheck().await.unwrap();
    assert_eq!(
        probe.currents(),
        polls,
        "a cleared sign-in is not polled again"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_network_error_keeps_the_snapshot_until_it_expires() {
    let (mut far, address) = remote(true).await;
    let link = Link::to(&address, true).await;
    let mut near = Local {
        idle: Some(IDLE),
        ..Local::mixed(&link.address)
    }
    .boot()
    .await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    sign_in(&desktop, "ann").await;

    link.set_open(false);
    let offline = rejection(desktop.recheck().await.unwrap_err());
    assert_eq!(code(&offline), (503, "unavailable"));
    assert!(
        keychain.load().unwrap().is_some(),
        "an unreachable remote is not a revocation"
    );
    assert_eq!(whoami(&desktop).await, Ok(json!("ann")));
    until(async || expired(&desktop).await).await;

    link.set_open(true);
    desktop.recheck().await.unwrap();
    assert_eq!(whoami(&desktop).await, Ok(json!("ann")));
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_offline_start_checks_the_placement_at_the_first_reconnect() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let link = Link::to(&address, false).await;
    let mut near = Local::mixed(&link.address).boot().await;
    let keychain = keychain();
    keychain.save("bob").unwrap();
    let desktop = desktop(&near, &keychain);

    let offline = rejection(desktop.restore().await.unwrap_err());
    assert_eq!(code(&offline), (503, "unavailable"));
    assert_eq!(probe.describes(), 0, "nothing to compare offline");
    assert_eq!(code(&whoami(&desktop).await.unwrap_err()).0, 401);

    link.set_open(true);
    desktop.recheck().await.unwrap();
    assert_eq!(
        probe.describes(),
        1,
        "the check runs at the first reconnect"
    );
    assert_eq!(whoami(&desktop).await, Ok(json!("bob")));
    desktop.recheck().await.unwrap();
    assert_eq!(probe.describes(), 1, "and only once");
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_placement_conflict_found_at_the_first_reconnect_clears_the_sign_in() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(false, probe.clone()).await;
    let link = Link::to(&address, false).await;
    let mut near = Local::mixed(&link.address).boot().await;
    let keychain = keychain();
    keychain.save("bob").unwrap();
    let desktop = desktop(&near, &keychain);
    desktop.restore().await.unwrap_err();
    assert_eq!(probe.describes(), 0);

    link.set_open(true);
    let conflict = rejection(desktop.recheck().await.unwrap_err());
    assert_eq!(code(&conflict), (500, "rpc_placement_conflict"));
    assert!(
        conflict["message"]
            .as_str()
            .unwrap()
            .contains("`test.local.whoami` runs locally"),
        "{conflict}"
    );
    assert_eq!(probe.describes(), 1);
    assert!(
        keychain.load().unwrap().is_none(),
        "a rejected placement leaves no token behind"
    );
    assert_eq!(code(&whoami(&desktop).await.unwrap_err()).0, 401);
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

/// 钥匙串锁着：连 entry 都建不出来。
struct Locked;

impl CredentialStoreApi for Locked {
    fn vendor(&self) -> String {
        "locked keychain for tests".to_owned()
    }

    fn id(&self) -> String {
        "locked".to_owned()
    }

    fn build(
        &self,
        _: &str,
        _: &str,
        _: Option<&HashMap<&str, &str>>,
    ) -> keyring_core::Result<Entry> {
        Err(Error::NoStorageAccess("the keychain is locked".into()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// 登录失败后：错误是 503 `authentication_unavailable`，没有取过快照，路由器没有 token，本机也没有身份。
async fn assert_not_signed_in(desktop: &Desktop, failure: &Value, probe: &Probe) {
    assert_eq!(code(failure), (503, "authentication_unavailable"));
    assert_eq!(probe.currents(), 0, "no snapshot was fetched");
    assert_eq!(code(&whoami(desktop).await.unwrap_err()).0, 401);
    let forwarded = call(desktop, "test.whoami", Value::Null).await.unwrap_err();
    assert_eq!(
        code(&forwarded).0,
        401,
        "the forwarded call carries no token"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_keychain_fails_the_sign_in() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local::mixed(&address).boot().await;
    let locked = Keychain::with_store(Arc::new(Locked), "dev.kxed.test");
    let desktop = desktop(&near, &locked);
    let failure = call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap_err();
    assert_not_signed_in(&desktop, &failure, &probe).await;
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keychain_that_refuses_the_write_fails_the_sign_in() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local::mixed(&address).boot().await;
    let store = keyring_core::mock::Store::new().unwrap();
    // 账号名与 `keychain.rs` 的 `ACCOUNT` 一致；mock 的 entry 按 (service, account) 复用同一个凭据。
    let entry = store
        .build("dev.kxed.test", "kxed-remote-token", None)
        .unwrap();
    entry
        .as_any()
        .downcast_ref::<keyring_core::mock::Cred>()
        .unwrap()
        .set_error(Error::NoStorageAccess("the write was denied".into()));
    let keychain = Keychain::with_store(store, "dev.kxed.test");
    let desktop = desktop(&near, &keychain);
    let failure = call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap_err();
    assert_not_signed_in(&desktop, &failure, &probe).await;
    assert!(
        keychain.load().unwrap().is_none(),
        "the refused write left nothing behind"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}
