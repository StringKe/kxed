//! `AuthPlugin::with_accounts()` 的账户表与认证记录同在 `SeaOrmPlugin` 的库里：库冻结或黑洞时带 token 的认证、登录与注册
//! 都在 `operation_timeout` 附近以 503 失败，故障前停用的账户的 token 始终被拒；故障解除后不重启即可登录与注册。

use super::server::{Engine, Server};
use super::{bounded, until_async, Fault, OPERATION_TIMEOUT};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, ExposeSecret, SecretString};
use kxed_plugin_auth::{
    AccountLogin, AppCtxAuth, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions,
};
use kxed_plugin_seaorm::SeaOrmPlugin;

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER of a PostgreSQL or MySQL round"]
async fn paused_accounts_fail_closed_and_recover_without_restart() {
    scenario(Fault::Pause).await;
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE of a PostgreSQL or MySQL round"]
async fn blackholed_accounts_fail_closed_and_recover_without_restart() {
    scenario(Fault::Blackhole).await;
}

fn harness(url: &str) -> PluginHarness {
    let limit = format!("{}ms", OPERATION_TIMEOUT.as_millis());
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("database.max_connections", 4)
        .config_override("database.min_connections", 0)
        .config_override("database.acquire_timeout", limit.as_str())
        .config_override("auth.stateful.operation_timeout", limit.as_str())
        .config_override("app.key", STANDARD.encode([7u8; MIN_APP_KEY_BYTES]))
        .config_override("auth.password.hash_memory_kib", 8)
        .config_override("auth.password.hash_iterations", 1)
        .config_override("auth.password.hash_parallelism", 1)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
}

fn password() -> SecretString {
    SecretString::from("correct horse battery")
}

fn status<T>(result: Result<T, AppErr>) -> u16 {
    result.err().expect("the call must fail").status().as_u16()
}

async fn sign_in(auth: &AuthSessions, principal: AuthPrincipal) -> String {
    let issued = auth
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    issued.token.expose_secret().to_owned()
}

async fn scenario(fault: Fault) {
    let mut server = Server::start(Engine::of_round());
    // 先等库容器接受连接；新起的 MySQL 头几次建连仍可能超过启动迁移的取连接期限，启动失败会回滚，重试到成功。
    server.connect().await.close().await.unwrap();
    let mut booted = None;
    until_async("the plugins start on the fresh database", async || {
        booted = harness(&server.url()).boot().await.ok();
        booted.is_some()
    })
    .await;
    let mut running = booted.expect("until_async returns only after a boot succeeded");
    let accounts = running.app().accounts().unwrap();
    let auth = running.require_state::<AuthSessions>().unwrap();

    let kept = accounts.register("kept", password()).await.unwrap();
    let kept_subject = kept.subject.clone();
    let kept_token = sign_in(&auth, kept).await;
    let disabled = accounts.register("disabled", password()).await.unwrap();
    let disabled_subject = disabled.subject.clone();
    let disabled_token = sign_in(&auth, disabled).await;
    assert!(accounts
        .set_disabled_of(disabled_subject.parse().unwrap(), true)
        .await
        .unwrap());
    assert_eq!(
        auth.authenticate_token(&disabled_token).await.err(),
        Some(AuthError::Unauthorized)
    );

    fault.inject(&mut server);
    for token in [&kept_token, &disabled_token] {
        let outcome = bounded(auth.authenticate_token(token)).await;
        assert_eq!(
            outcome.err(),
            Some(AuthError::Unavailable),
            "authentication must fail closed while the account table is unreachable"
        );
    }
    // 登录额度在查库之前计数：故障中每个用户名只登录一次，恢复后的那次仍在额度内。
    assert_eq!(
        status(bounded(accounts.login("kept", password())).await),
        503
    );
    assert_eq!(
        status(bounded(accounts.register("during", password())).await),
        503
    );

    fault.heal(&mut server);
    until_async("authentication after the outage", async || {
        auth.authenticate_token(&kept_token)
            .await
            .is_ok_and(|identity| identity.subject() == kept_subject)
    })
    .await;
    until_async("the account table answers after the outage", async || {
        accounts
            .find_by_username("kept")
            .await
            .is_ok_and(|found| found.is_some())
    })
    .await;
    until_async("the disabled account stays refused", async || {
        match auth.authenticate_token(&disabled_token).await {
            Ok(identity) => panic!("a disabled account authenticated: {}", identity.subject()),
            Err(error) => error == AuthError::Unauthorized,
        }
    })
    .await;
    let AccountLogin::Authenticated(principal) = accounts.login("kept", password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    let token = sign_in(&auth, principal).await;
    let identity = auth.authenticate_token(&token).await.unwrap();
    assert_eq!(identity.subject(), kept_subject);
    let fresh = accounts.register("after", password()).await.unwrap();
    let fresh_token = sign_in(&auth, fresh).await;
    let fresh = auth.authenticate_token(&fresh_token).await;
    assert_eq!(
        fresh.err(),
        None,
        "a token issued after recovery must authenticate"
    );
    running.shutdown().await.unwrap();
}
