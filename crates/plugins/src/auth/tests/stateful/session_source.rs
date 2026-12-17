//! 认证记录携带登录来源：`ip` 与 `user_agent` 随记录写入并经 `sessions` 与 `session` 读回，`User-Agent` 长度受界；缺少来源字段的记录反序列化为空。

use crate::auth::{
    AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginOptions, MemoryAuthStore,
    StatefulAuthConfig, StoredAuthSession,
};
use std::net::IpAddr;

pub(super) async fn source_contract(store: impl AuthStore) {
    let auth = super::sessions(store, StatefulAuthConfig::default());
    let ip: IpAddr = "203.0.113.7".parse().unwrap();
    // 前缀 11 字节加 244 个 a 后跟一个 3 字节字符：256 字节的上限落在字符中间，只能退到 255。
    let long = format!("{}{}", "a".repeat(244), "界");
    let with_source = LoginOptions {
        ip: Some(ip),
        user_agent: Some(format!("Mozilla/5.0\r\n{long}")),
        ..LoginOptions::default()
    };
    let issued = auth
        .issue_token(AuthPrincipal::new("source-user"), with_source)
        .await
        .unwrap();
    let bare = auth
        .issue_token(AuthPrincipal::new("source-user"), LoginOptions::default())
        .await
        .unwrap();

    let listed = auth.sessions("source-user").await.unwrap();
    let find = |id: &str| listed.iter().find(|info| info.id == id).unwrap();
    let recorded = find(&issued.session.id);
    assert_eq!(recorded.ip, Some(ip));
    let agent = recorded.user_agent.as_deref().unwrap();
    assert!(agent.starts_with("Mozilla/5.0aaaa"));
    assert!(!agent.contains('\r'));
    assert!(agent.len() <= 256 && !agent.ends_with('界'));
    assert_eq!(agent.len(), 256 - 1);
    let loaded = auth.session(&issued.session.id).await.unwrap().unwrap();
    assert_eq!(
        (loaded.ip, loaded.user_agent),
        (recorded.ip, recorded.user_agent.clone())
    );

    let anonymous = find(&bare.session.id);
    assert_eq!(
        (anonymous.ip, anonymous.user_agent.as_deref()),
        (None, None)
    );
}

#[tokio::test]
async fn session_source_is_recorded_and_bounded_in_the_memory_store() {
    source_contract(MemoryAuthStore::new(64).unwrap()).await;
}

#[test]
fn session_source_is_empty_for_records_written_before_it_existed() {
    let record = StoredAuthSession {
        info: AuthSessionInfo {
            id: "a".repeat(32),
            guard: super::user(),
            subject: "alice".into(),
            tenant: None,
            kind: AuthKind::Session,
            device: String::new(),
            abilities: vec!["*".into()],
            created_at: 1_000,
            created_at_ms: 0,
            expires_at: 1_060,
            last_seen_at: 1_000,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: Some("198.51.100.1".parse().unwrap()),
            user_agent: Some("curl/8".into()),
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new("alice"),
        token_hash: None,
        cookie_id: None,
    };
    let mut json = serde_json::to_value(&record).unwrap();
    let info = json["info"].as_object_mut().unwrap();
    info.remove("ip");
    info.remove("user_agent");
    let read: StoredAuthSession = serde_json::from_value(json).unwrap();
    assert_eq!((read.info.ip, read.info.user_agent), (None, None));
}
