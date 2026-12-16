use super::support::{basic_auth, build_harness, send_form, send_get};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::{OAuthProviderStore, OAuthProviderTables, SqlOAuthProviderStore};
use crate::seaorm::SqlDialect;
use axum::http::header::LOCATION;
use axum::http::StatusCode;
use kxed_core::audit::ActorIdKind;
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

    // 1. 授权码并发兑换：8 并发仅 1 成功，且后续重放吊销令牌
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

    // 2. 正常签发新码 -> 兑换 -> 刷新轮换 -> 旧 refresh 重放吊销整条链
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
