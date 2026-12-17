//! 撤销操作者、伪造模拟者拒绝与缺省字段反序列化。

use super::Fixture;
use crate::auth::{AuthError, AuthPrincipal, LoginOptions, RevokeScope, StoredAuthSession};
use crate::session::Session;

/// 撤销操作者自己的会话同样结束他正在进行的模拟，退出模拟也换不回一条新会话。
#[tokio::test]
async fn revoking_the_operator_ends_the_impersonation_without_a_new_session() {
    operator_revocation(Fixture::new().await).await;
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sqlite_revoking_the_operator_ends_the_impersonation_without_a_new_session() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "kxed-impersonate-{}-{nanos}.sqlite",
        std::process::id()
    ));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let database = sea_orm::Database::connect(url).await.unwrap();
    let ids = kxed_core::audit::ActorIdKind::Varchar(64);
    crate::auth::SqlAuthStore::migrate(&database, ids)
        .await
        .unwrap();
    let store = crate::auth::SqlAuthStore::new(database, "impersonate")
        .await
        .unwrap();
    operator_revocation(Fixture::with_store(store).await).await;
    std::fs::remove_file(path).unwrap();
}

async fn operator_revocation(mut fixture: Fixture) {
    let root = fixture.signed_in("root").await;
    let acting = fixture.impersonate(&root, "alice").await.unwrap();
    assert!(fixture.identity(&acting).await.is_some());
    assert_eq!(
        fixture.auth.revoke("root", RevokeScope::All).await.unwrap(),
        1
    );
    assert!(fixture.identity(&acting).await.is_none());
    let stopped = fixture.auth.stop_impersonating(&acting).await;
    assert_eq!(stopped.map(|_| ()), Err(AuthError::Unauthorized));
    assert!(fixture.auth.sessions("root").await.unwrap().is_empty());
    fixture.running.shutdown().await.unwrap();
}

/// 模拟者只由 `impersonate` 写入：带模拟者的 principal 交给 `login` 或 `issue_token` 都被拒绝，伪造不出审计操作者。
#[tokio::test]
async fn sign_in_refuses_a_principal_that_names_an_impersonator() {
    let mut fixture = Fixture::new().await;
    let mut forged = fixture.stamps.principal("alice");
    forged.impersonation = Some(crate::auth::stateful::Impersonation {
        operator: Box::new(fixture.stamps.principal("root")),
        session: "a".repeat(32),
    });
    let session = Session::new(None, fixture.records.clone(), None);
    let login = fixture
        .auth
        .login(&session, forged.clone(), LoginOptions::default());
    assert_eq!(login.await.map(|_| ()), Err(AuthError::Invalid));
    let token = fixture
        .auth
        .issue_token(forged, LoginOptions::default())
        .await;
    assert_eq!(token.map(|_| ()), Err(AuthError::Invalid));
    fixture.running.shutdown().await.unwrap();
}

/// 缺少 `remember` 与 `impersonator` 字段的 JSON 记录反序列化为 `false` 与 `None`。
#[test]
fn a_record_written_before_impersonation_reads_back() {
    let record = StoredAuthSession {
        info: crate::auth::AuthSessionInfo {
            id: "a".repeat(32),
            guard: kxed_core::GuardName::new("user").unwrap(),
            subject: "alice".into(),
            tenant: None,
            kind: crate::auth::AuthKind::Session,
            device: String::new(),
            abilities: vec!["*".into()],
            created_at: 1_000,
            created_at_ms: 0,
            expires_at: 1_060,
            last_seen_at: 1_000,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new("alice"),
        token_hash: None,
        cookie_id: None,
    };
    let mut json = serde_json::to_value(&record).unwrap();
    let info = json["info"].as_object_mut().unwrap();
    info.remove("remember");
    info.remove("impersonator");
    assert!(json["principal"].get("impersonation").is_none());
    let read: StoredAuthSession = serde_json::from_value(json).unwrap();
    assert_eq!((read.info.remember, read.info.impersonator), (false, None));
    assert!(read.principal.impersonator().is_none());
}
