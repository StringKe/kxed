//! 认证 SQL 存储的库进程冻结（`docker pause`）与网络黑洞：故障期间每次认证、签发、撤销与健康检查都在
//! `operation_timeout` 附近以 `Unavailable` 失败，已撤销的 token 不会因存储不可达而放行；故障解除后不重开连接池即恢复。
#![cfg(feature = "storage-sql")]

mod accounts;
mod partition;
mod server;

use kxed_core::audit::ActorIdKind;
use kxed_core::testing::{geometric_midpoint, EVENT_LIMIT, STORAGE_SETTLE};
use kxed_core::{ExposeSecret, GuardName};
use kxed_plugin_auth::{
    AuthError, AuthPrincipal, AuthSessionValidator, AuthSessions, IssuedToken, LoginOptions,
    SqlAuthStore, StatefulAuthConfig, StoredAuthSession,
};
use server::{Engine, Server};
use std::future::Future;
use std::time::Duration;

const ACTOR_IDS: ActorIdKind = ActorIdKind::Varchar(64);
/// 与 `server::CONNECT_LIMIT` 相同：存储调用由它封顶，故障期间的失败与挂到守护上限相差 5 倍以上。
const OPERATION_TIMEOUT: Duration = server::CONNECT_LIMIT;
const RECOVERY_POLL: Duration = Duration::from_millis(200);

struct Accepting;

impl AuthSessionValidator for Accepting {
    async fn valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Pause,
    Blackhole,
}

impl Fault {
    fn inject(self, server: &mut Server) {
        match self {
            Self::Pause => server.pause(),
            Self::Blackhole => server.blackhole(),
        }
    }

    fn heal(self, server: &mut Server) {
        match self {
            Self::Pause => server.unpause(),
            Self::Blackhole => server.unblackhole(),
        }
    }
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER of a PostgreSQL or MySQL round"]
async fn paused_auth_database_fails_closed_and_recovers_without_reopening() {
    scenario(Fault::Pause).await;
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE of a PostgreSQL or MySQL round"]
async fn blackholed_auth_database_fails_closed_and_recovers_without_reopening() {
    scenario(Fault::Blackhole).await;
}

async fn scenario(fault: Fault) {
    let mut server = Server::start(Engine::of_round());
    let database = server.connect().await;
    // 同 partition：新起的 MySQL 头几次建连可能超过 `CONNECT_LIMIT`，迁移幂等，重试到成功。
    until_async("the auth tables are migrated", async || {
        SqlAuthStore::migrate(&database, ACTOR_IDS).await.is_ok()
    })
    .await;
    let store = SqlAuthStore::new(database.clone(), "outage").await.unwrap();
    let config = StatefulAuthConfig {
        operation_timeout: OPERATION_TIMEOUT,
        ..StatefulAuthConfig::default()
    };
    let guard = GuardName::new("user").unwrap();
    let auth = AuthSessions::new(guard, store, Accepting, config, ACTOR_IDS).unwrap();

    let kept = issue(&auth, "kept").await;
    let doomed = issue(&auth, "doomed").await;
    let revoked = issue(&auth, "revoked").await;
    let identity = auth
        .authenticate_token(revoked.token.expose_secret())
        .await
        .unwrap();
    assert!(auth.revoke_current(&identity).await.unwrap());
    assert_eq!(rejection(&auth, &revoked).await, AuthError::Unauthorized);
    let doomed_identity = auth
        .authenticate_token(doomed.token.expose_secret())
        .await
        .unwrap();

    fault.inject(&mut server);
    for token in [&kept, &revoked] {
        let outcome = bounded(auth.authenticate_token(token.token.expose_secret())).await;
        assert_eq!(
            outcome.err(),
            Some(AuthError::Unavailable),
            "authentication must fail closed"
        );
    }
    let issued =
        bounded(auth.issue_token(AuthPrincipal::new("during"), LoginOptions::default())).await;
    assert_eq!(issued.err(), Some(AuthError::Unavailable));
    let revoke = bounded(auth.revoke_current(&doomed_identity)).await;
    assert_eq!(
        revoke,
        Err(AuthError::Unavailable),
        "a revoke must not report success while the store is unreachable"
    );
    assert_eq!(bounded(auth.health()).await, Err(AuthError::Unavailable));

    fault.heal(&mut server);
    until_async("authentication after the outage", async || {
        auth.authenticate_token(kept.token.expose_secret())
            .await
            .is_ok_and(|identity| identity.subject() == "kept")
    })
    .await;
    assert_eq!(auth.health().await, Ok(()));
    assert_eq!(rejection(&auth, &revoked).await, AuthError::Unauthorized);
    // 故障中那次撤销的语句可能已发出并在恢复后落盘，重做时撤销到 0 行或 1 行都对，之后必须拒绝。
    auth.revoke_current(&doomed_identity).await.unwrap();
    assert_eq!(rejection(&auth, &doomed).await, AuthError::Unauthorized);
    let fresh = issue(&auth, "fresh").await;
    let identity = auth
        .authenticate_token(fresh.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "fresh");
    database.close().await.unwrap();
}

async fn issue(auth: &AuthSessions, subject: &str) -> IssuedToken {
    auth.issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap()
}

async fn rejection(auth: &AuthSessions, token: &IssuedToken) -> AuthError {
    match auth.authenticate_token(token.token.expose_secret()).await {
        Ok(_) => panic!("the token must be rejected"),
        Err(error) => error,
    }
}

/// 故障中的存储调用由 `operation_timeout` 封顶；挂到守护上限说明封顶失效。
async fn bounded<T>(call: impl Future<Output = T>) -> T {
    tokio::time::timeout(geometric_midpoint(OPERATION_TIMEOUT, EVENT_LIMIT), call)
        .await
        .expect("an auth store call outlived operation_timeout during the outage")
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(RECOVERY_POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}
