//! 只有一个认证实例与库分区：另一个实例照常读写，在此期间撤销的 token 在分区解除后也被这个实例拒绝；
//! 分区期间被隔离的实例对这个 token 的认证以 `Unavailable` 失败，不凭任何本地状态放行。

use super::server::{Engine, Server};
use super::{bounded, issue, rejection, until_async, Accepting, ACTOR_IDS, OPERATION_TIMEOUT};
use kxed_core::{ExposeSecret, GuardName};
use kxed_plugin_auth::sea_orm::DatabaseConnection;
use kxed_plugin_auth::{AuthError, AuthSessions, SqlAuthStore, StatefulAuthConfig};

const NAMESPACE: &str = "partition";

async fn instance(database: DatabaseConnection) -> AuthSessions {
    let store = SqlAuthStore::new(database, NAMESPACE).await.unwrap();
    let config = StatefulAuthConfig {
        operation_timeout: OPERATION_TIMEOUT,
        ..StatefulAuthConfig::default()
    };
    let guard = GuardName::new("user").unwrap();
    AuthSessions::new(guard, store, Accepting, config, ACTOR_IDS).unwrap()
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE of a PostgreSQL or MySQL round"]
async fn blackholed_link_of_one_instance_keeps_a_revocation_made_by_another() {
    let mut server = Server::start(Engine::of_round());
    let isolated_path = server.address.clone();
    let healthy_path = server.second_address();
    let isolated_database = server.connect_to(&isolated_path).await;
    let healthy_database = server.connect_to(&healthy_path).await;
    // 新起的 MySQL 头几次建连较慢，`CONNECT_LIMIT` 内取不到连接时迁移返回 `Unavailable`；迁移幂等，重试到成功。
    until_async("the auth tables are migrated", async || {
        SqlAuthStore::migrate(&healthy_database, ACTOR_IDS)
            .await
            .is_ok()
    })
    .await;
    let isolated = instance(isolated_database.clone()).await;
    let healthy = instance(healthy_database.clone()).await;

    let doomed = issue(&healthy, "doomed").await;
    let kept = issue(&healthy, "kept").await;
    for token in [&doomed, &kept] {
        until_async(
            "the other instance reads the same store before the cut",
            async || {
                isolated
                    .authenticate_token(token.token.expose_secret())
                    .await
                    .is_ok()
            },
        )
        .await;
    }

    server.cut(&isolated_path);
    let during = bounded(isolated.authenticate_token(doomed.token.expose_secret())).await;
    assert_eq!(
        during.err(),
        Some(AuthError::Unavailable),
        "the cut-off instance must fail closed"
    );
    let identity = healthy
        .authenticate_token(doomed.token.expose_secret())
        .await
        .expect("the other instance still reads the store");
    assert!(healthy.revoke_current(&identity).await.unwrap());
    assert_eq!(rejection(&healthy, &doomed).await, AuthError::Unauthorized);
    let fresh = issue(&healthy, "fresh").await;

    server.heal(&isolated_path);
    // 分区期间被放弃的语句要等 TCP 重传送达后才归还连接，恢复初期取不到连接仍是 `Unavailable`；
    // 撤销过的 token 在此期间与之后都不能认证成功。
    until_async(
        "the revoked token is refused by the instance that was cut off",
        async || match isolated
            .authenticate_token(doomed.token.expose_secret())
            .await
        {
            Ok(identity) => panic!(
                "the cut-off instance accepted a token revoked during the cut: {}",
                identity.subject()
            ),
            Err(error) => error == AuthError::Unauthorized,
        },
    )
    .await;
    for (token, subject) in [(&kept, "kept"), (&fresh, "fresh")] {
        until_async(
            "the cut-off instance authenticates live tokens again",
            async || {
                isolated
                    .authenticate_token(token.token.expose_secret())
                    .await
                    .is_ok_and(|identity| identity.subject() == subject)
            },
        )
        .await;
    }
    isolated_database.close().await.unwrap();
    healthy_database.close().await.unwrap();
}
