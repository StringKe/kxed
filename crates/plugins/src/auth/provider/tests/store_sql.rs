use super::support::{basic_auth, build_harness, send_form, send_get};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, MemoryOAuthProviderStore, OAuthProviderStore,
    OAuthProviderTables, SqlOAuthProviderStore,
};
use crate::seaorm::SqlDialect;
use kxed_core::audit::ActorIdKind;
use kxed_core::http::StatusCode;
use kxed_core::http::header::LOCATION;
use sea_orm::Database;
use serde_json::Value;
use std::sync::Arc;
use url::Url;

#[tokio::test]
async fn sql_store_end_to_end_concurrent_code_and_refresh_replay_on_sqlite() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlOAuthProviderStore::new(db));
    // 幂等建表两次均应成功
    store.ensure_schema().await.unwrap();
    store.ensure_schema().await.unwrap();

    let h = build_harness(
        Some(Arc::clone(&store) as Arc<dyn OAuthProviderStore>),
        |_| {},
    )
    .await;
    let verifier = "sqlite-pkce-verifier-0123456789abcdefghijklmnopqrstuv";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";

    // 8 个请求并发兑换同一授权码仅 1 个成功，其余按重放处理并吊销该授权已签发的令牌
    let (st, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid%20offline_access&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let code = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    let mut handles = Vec::new();
    for _ in 0..8 {
        let router = h.router.clone();
        let code = code.clone();
        handles.push(tokio::spawn(async move {
            send_form(
                &router,
                "/oauth2/token",
                Some(&basic_auth("web-app", "web-secret")),
                &[
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", cb),
                    ("code_verifier", verifier),
                ],
            )
            .await
        }));
    }
    let mut ok_count = 0;
    for handle in handles {
        if handle.await.unwrap().0 == StatusCode::OK {
            ok_count += 1;
        }
    }
    assert_eq!(ok_count, 1);

    // 正常签发新码 -> 兑换 -> 刷新轮换 -> 旧 refresh 重放吊销整条链
    let (_, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid%20offline_access&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    let code2 = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code2),
            ("redirect_uri", cb),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rt1 = serde_json::from_str::<Value>(&body).unwrap()["refresh_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", &rt1)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rt2 = serde_json::from_str::<Value>(&body).unwrap()["refresh_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // 重放 rt1 -> rt2 必须一并被吊销
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", &rt1)],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", &rt2)],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[test]
fn mysql_and_tidb_ddl_include_comments_audit_columns_and_datetime6() {
    let tables = OAuthProviderTables::default();
    let stmts = crate::auth::provider::store::sql_ddl_for_test(
        SqlDialect::TiDb,
        &tables,
        ActorIdKind::BigInt,
    );
    let joined = stmts.join("\n");
    assert!(joined.contains("DATETIME(6)"));
    assert!(joined.contains("COMMENT = 'OAuth 2.1 / OIDC 客户端登记表'"));
    assert!(joined.contains("COMMENT '创建时间'"));
    assert!(joined.contains("COMMENT '软删除时间'"));
    assert!(joined.contains("created_by_id"));
    assert!(joined.contains("deleted_by_type"));
}

#[tokio::test]
async fn broadcast_backchannel_logout_covers_all_active_clients_and_secret_env_fails_closed() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlOAuthProviderStore::new(db));
    store.ensure_schema().await.unwrap();

    let h = build_harness(
        Some(Arc::clone(&store) as Arc<dyn crate::auth::provider::OAuthProviderStore>),
        |cfg| {
            cfg.clients[0].backchannel_logout_uri =
                Some("https://app.example.com/backchannel".to_owned());
            let mut inactive = cfg.clients[0].clone();
            inactive.client_id = "unset-secret-client".to_owned();
            inactive.client_secret = None;
            inactive.client_secret_env = Some("KXED_TEST_NONEXISTENT_OIDC_SECRET_XYZ".to_owned());
            inactive.backchannel_logout_uri =
                Some("https://inactive.example.com/backchannel".to_owned());
            cfg.clients.push(inactive);
        },
    )
    .await;

    // client_secret_env 指向的环境变量缺失时必须 fail-closed（is_confidential=true, is_active=false），不能降级成公开客户端
    let inactive = store
        .find_client("unset-secret-client")
        .await
        .unwrap()
        .unwrap();
    assert!(inactive.is_confidential);
    assert!(!inactive.is_active);
    assert!(inactive.client_secret_hash.is_none());

    // 即使从未签发 token，broadcast_backchannel_logout 也会向所有活跃且配置了 backchannel_logout_uri 的客户端入队
    let mut extra = serde_json::Map::new();
    extra.insert(
        "action".to_owned(),
        serde_json::Value::String("deactivate".to_owned()),
    );
    let count = h
        .service
        .broadcast_backchannel_logout("emp_never_logged_in", None, extra)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let now = crate::auth::provider::crypto::now_unix_secs().unwrap();
    let due = store.due_logout_deliveries(now + 60, 10).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].client_id, "web-app");
    assert_eq!(due[0].extra_claims["action"], "deactivate");

    // 单行转义 \n 的 PEM 应能正常加载
    let escaped_pem = super::support::TEST_RSA_PEM.replace('\n', "\\n");
    let loaded = crate::auth::provider::SigningKey::from_pem(
        crate::auth::provider::SigningAlgorithm::Rs256,
        Some("rsa-escaped".to_owned()),
        &escaped_pem,
    )
    .unwrap();
    assert_eq!(loaded.kid(), "rsa-escaped");
}

#[tokio::test]
async fn sql_store_evolves_legacy_clients_table_and_preserves_secret_hash() {
    use sea_orm::{ConnectionTrait, Statement};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let backend = db.get_database_backend();
    // 模拟线上已建旧版 16 业务列结构（不含 client_type / secrets_json / last_used_at 等新列）
    let legacy_ddl = "CREATE TABLE hub_oauth_clients (\
        id BIGINT NOT NULL PRIMARY KEY, \
        client_id VARCHAR(128) NOT NULL, \
        client_name VARCHAR(255) NOT NULL, \
        client_secret_hash VARCHAR(128) NULL, \
        is_confidential SMALLINT NOT NULL DEFAULT 0, \
        is_active SMALLINT NOT NULL DEFAULT 1, \
        skip_consent SMALLINT NOT NULL DEFAULT 0, \
        access_token_format VARCHAR(16) NULL, \
        redirect_uris_json TEXT NOT NULL, \
        post_logout_redirect_uris_json TEXT NOT NULL, \
        grant_types_json TEXT NOT NULL, \
        response_types_json TEXT NOT NULL, \
        allowed_scopes_json TEXT NOT NULL, \
        audiences_json TEXT NOT NULL, \
        backchannel_logout_uri VARCHAR(512) NULL, \
        is_dynamic SMALLINT NOT NULL DEFAULT 0, \
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP), \
        created_by_id BIGINT NOT NULL DEFAULT 0, \
        created_by_type VARCHAR(32) NOT NULL DEFAULT '', \
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP), \
        updated_by_id BIGINT NOT NULL DEFAULT 0, \
        updated_by_type VARCHAR(32) NOT NULL DEFAULT '', \
        deleted_at TEXT NULL, \
        deleted_by_id BIGINT NULL, \
        deleted_by_type VARCHAR(32) NULL)";
    db.execute_raw(Statement::from_string(backend, legacy_ddl))
        .await
        .unwrap();
    let legacy_hash = crate::auth::provider::crypto::hash_secret("legacy-prod-secret");
    let insert_legacy = format!(
        "INSERT INTO hub_oauth_clients (id, client_id, client_name, client_secret_hash, \
         is_confidential, is_active, skip_consent, access_token_format, redirect_uris_json, \
         post_logout_redirect_uris_json, grant_types_json, response_types_json, \
         allowed_scopes_json, audiences_json, backchannel_logout_uri, is_dynamic, \
         created_at, updated_at) VALUES (1, 'growth', '增长平台', '{legacy_hash}', 1, 1, 1, \
         'opaque', '[\"https://aa.mipaio.com/sso/callback\"]', '[\"https://aa.mipaio.com/login\"]', \
         '[\"authorization_code\",\"client_credentials\"]', '[\"code\"]', '[\"openid\",\"profile\"]', \
         '[]', 'https://aa.mipaio.com/sso/backchannel-logout', 0, \
         '2026-12-17T00:00:00Z', '2026-12-17T00:00:00Z')"
    );
    db.execute_raw(Statement::from_string(backend, insert_legacy))
        .await
        .unwrap();

    let tables = OAuthProviderTables::with_prefix("hub").unwrap();
    let store = Arc::new(SqlOAuthProviderStore::with_tables(
        db,
        tables,
        ActorIdKind::BigInt,
    ));
    store.ensure_schema().await.unwrap();
    store.ensure_schema().await.unwrap();

    let loaded = store.find_client("growth").await.unwrap().unwrap();
    assert!(loaded.is_confidential);
    assert!(loaded.is_active);
    assert_eq!(loaded.effective_secrets().len(), 1);
    assert_eq!(loaded.effective_secrets()[0].secret_hash, legacy_hash);

    let h = build_harness(
        Some(Arc::clone(&store) as Arc<dyn OAuthProviderStore>),
        |cfg| cfg.clients.clear(),
    )
    .await;
    let (status, _, _) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("growth", "legacy-prod-secret")),
        &[("grant_type", "client_credentials"), ("scope", "profile")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// 完结满 7 天的登出投递随过期记录清掉；刚完结的留着排查，没投出去的无论多久都不能删。
#[tokio::test]
async fn cleanup_removes_only_logout_deliveries_finished_long_ago() {
    let sql = SqlOAuthProviderStore::new(Database::connect("sqlite::memory:").await.unwrap());
    sql.ensure_schema().await.unwrap();
    let stores: [Arc<dyn OAuthProviderStore>; 2] =
        [Arc::new(sql), Arc::new(MemoryOAuthProviderStore::new())];
    let now = 1_766_000_000;
    let day = 86_400;
    for store in stores {
        for (jti, status, at) in [
            (
                "old-delivered",
                LogoutDeliveryStatus::Delivered,
                now - 8 * day,
            ),
            ("old-failed", LogoutDeliveryStatus::Failed, now - 8 * day),
            (
                "new-delivered",
                LogoutDeliveryStatus::Delivered,
                now - 6 * day,
            ),
            ("old-pending", LogoutDeliveryStatus::Pending, now - 30 * day),
        ] {
            store
                .enqueue_logout_delivery(LogoutDeliveryJob {
                    jti: jti.into(),
                    client_id: "web-app".into(),
                    backchannel_logout_uri: "https://app.example.com/logout".into(),
                    subject: "emp_1".into(),
                    sid: None,
                    extra_claims: serde_json::Map::new(),
                    status,
                    attempts: 1,
                    next_attempt_at: at,
                    last_error: None,
                })
                .await
                .unwrap();
        }
        assert_eq!(store.purge_expired_batch(now, 10).await.unwrap(), 2);
        assert_eq!(store.purge_expired_batch(now, 10).await.unwrap(), 0);
        let pending = store.due_logout_deliveries(now, 10).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].jti, "old-pending");
        assert_eq!(
            store.purge_expired_batch(now + 2 * day, 10).await.unwrap(),
            1
        );
    }
}
