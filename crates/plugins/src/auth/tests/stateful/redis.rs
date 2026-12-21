use crate::auth::config::is_valid_redis_key_prefix;
use crate::auth::stateful::store::redis_ops::{
    absolute_ttl_secs, encode_record, index_ttl_secs, is_valid_namespace, lock_key, record_key,
    record_ttl_secs, subject_key,
};
use crate::auth::{
    AuthBackendKind, AuthConfig, AuthError, AuthKind, AuthPlugin, AuthPrincipal, AuthSessionInfo,
    StoredAuthSession,
};
use crate::redis::cluster::{group_keys_by_slot, is_same_slot, key_slot};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::{ConfigLoader, GuardName, ProcessLocalSurface};
use std::collections::BTreeSet;

fn sample_session(
    id: &str,
    subject: &str,
    now: i64,
    expires_at: i64,
    idle_secs: u64,
) -> StoredAuthSession {
    let guard = GuardName::new("user").unwrap();
    StoredAuthSession {
        info: AuthSessionInfo {
            id: id.to_owned(),
            guard,
            subject: subject.to_owned(),
            tenant: Some("acme".to_owned()),
            kind: AuthKind::Token,
            device: "laptop".to_owned(),
            abilities: vec!["*".to_owned()],
            created_at: now,
            created_at_ms: 0,
            expires_at,
            last_seen_at: now,
            idle_secs,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new(subject).with_tenant("acme"),
        token_hash: Some("deadbeef".repeat(8)),
        cookie_id: None,
    }
}

#[test]
fn key_construction_and_namespace_isolation() {
    let rec_a = record_key("app_a", "user", "0123456789abcdef0123456789abcdef");
    let rec_b = record_key("app_b", "user", "0123456789abcdef0123456789abcdef");
    let rec_admin = record_key("app_a", "admin", "0123456789abcdef0123456789abcdef");
    assert_eq!(
        rec_a,
        "app_a:auth:user:rec:0123456789abcdef0123456789abcdef"
    );
    assert_ne!(rec_a, rec_b);
    assert_ne!(rec_a, rec_admin);

    let sub_a = subject_key("app_a", "user", "alice@example.com");
    let sub_b = subject_key("app_b", "user", "alice@example.com");
    let lck_a = lock_key("app_a", "user", "alice@example.com");
    assert!(sub_a.starts_with("app_a:auth:user:{sub:"));
    assert!(sub_a.ends_with("}:idx"));
    assert!(lck_a.starts_with("app_a:auth:user:{sub:"));
    assert!(lck_a.ends_with("}:lock"));
    assert!(!sub_a.contains("alice@example.com"));
    assert!(!lck_a.contains("alice@example.com"));
    assert_ne!(sub_a, sub_b);
    assert!(is_same_slot(&[&sub_a, &lck_a]));

    assert!(is_valid_namespace("user"));
    assert!(is_valid_namespace("admin_v2.guard-1"));
    assert!(!is_valid_namespace(""));
    assert!(!is_valid_namespace("bad:ns"));
    assert!(!is_valid_namespace(&"a".repeat(65)));

    assert!(is_valid_redis_key_prefix("kxed"));
    assert!(is_valid_redis_key_prefix("prod:my_app-1"));
    assert!(!is_valid_redis_key_prefix(""));
    assert!(!is_valid_redis_key_prefix(":leading"));
    assert!(!is_valid_redis_key_prefix("trailing:"));
    assert!(!is_valid_redis_key_prefix("has space"));
    assert!(!is_valid_redis_key_prefix(&"p".repeat(65)));
}

#[test]
fn serialization_and_decode_body_guards_against_corruption() {
    let now = 1_700_000_000;
    let id = "a".repeat(32);
    let session = sample_session(&id, "alice", now, now + 300, 60);
    let (body, ttl) = encode_record(&session, now).unwrap();
    assert_eq!(ttl, 60);
    assert!(body.contains("token_hash"));

    let decoded = StoredAuthSession::decode_body(&body, &id).unwrap();
    assert_eq!(decoded.info.id, id);
    assert_eq!(decoded.principal.subject, "alice");
    assert_eq!(decoded.token_hash, session.token_hash);

    assert_eq!(
        StoredAuthSession::decode_body(&body, &"b".repeat(32)).err(),
        Some(AuthError::Unavailable)
    );
    assert_eq!(
        StoredAuthSession::decode_body("{not-json", &id).err(),
        Some(AuthError::Unavailable)
    );
    assert_eq!(
        StoredAuthSession::decode_body(&"x".repeat(32_769), &id).err(),
        Some(AuthError::Unavailable)
    );

    let expired = sample_session(&id, "alice", now - 100, now, 0);
    assert_eq!(encode_record(&expired, now).err(), Some(AuthError::Invalid));
}

#[test]
fn ttl_and_index_expiry_calculations() {
    let now = 1_700_000_000;
    let id = "c".repeat(32);
    let abs_only = sample_session(&id, "alice", now, now + 600, 0);
    assert_eq!(record_ttl_secs(&abs_only.info, now), Some(600));
    assert_eq!(record_ttl_secs(&abs_only.info, now + 600), None);

    let idle_shorter = sample_session(&id, "alice", now, now + 600, 120);
    assert_eq!(record_ttl_secs(&idle_shorter.info, now), Some(120));
    assert_eq!(record_ttl_secs(&idle_shorter.info, now + 120), None);

    let abs_shorter = sample_session(&id, "alice", now, now + 30, 120);
    assert_eq!(record_ttl_secs(&abs_shorter.info, now), Some(30));

    // 滑动续期会话（绝对有效期 7d > 闲置超时 30m）：索引 TTL 按绝对有效期计算，防滑动续期后索引提前过期。
    let sliding = sample_session(&id, "alice", now, now + 604_800, 1_800);
    assert_eq!(record_ttl_secs(&sliding.info, now), Some(1_800));
    let abs_ttl = absolute_ttl_secs(&sliding.info, now).unwrap();
    assert_eq!(abs_ttl, 604_800);
    assert_eq!(index_ttl_secs(-2, abs_ttl), 604_860);

    assert_eq!(index_ttl_secs(-2, 120), 180);
    assert_eq!(index_ttl_secs(-1, 120), 180);
    assert_eq!(index_ttl_secs(50, 120), 180);
    assert_eq!(index_ttl_secs(500, 120), 500);
}

#[test]
fn auth_backend_kind_parses_redis_valkey_and_sql_aliases() {
    assert_eq!(
        serde_json::from_str::<AuthBackendKind>("\"memory\"").unwrap(),
        AuthBackendKind::Memory
    );
    assert_eq!(
        serde_json::from_str::<AuthBackendKind>("\"redis\"").unwrap(),
        AuthBackendKind::Redis
    );
    assert_eq!(
        serde_json::from_str::<AuthBackendKind>("\"valkey\"").unwrap(),
        AuthBackendKind::Redis
    );
    assert_eq!(
        serde_json::from_str::<AuthBackendKind>("\"database\"").unwrap(),
        AuthBackendKind::Database
    );
    assert_eq!(
        serde_json::from_str::<AuthBackendKind>("\"sql\"").unwrap(),
        AuthBackendKind::Database
    );
    assert!(serde_json::from_str::<AuthBackendKind>("\"unknown\"").is_err());

    let cfg = ConfigLoader::testing()
        .with_override("auth.backend", "valkey")
        .unwrap()
        .with_override("auth.redis_key_prefix", "billing_app")
        .unwrap()
        .load()
        .unwrap()
        .config::<AuthConfig>()
        .unwrap();
    assert_eq!(cfg.backend, AuthBackendKind::Redis);
    assert_eq!(cfg.redis_key_prefix.as_deref(), Some("billing_app"));

    let bad_prefix = ConfigLoader::testing()
        .with_override("auth.redis_key_prefix", "bad prefix:")
        .unwrap()
        .load()
        .unwrap()
        .config::<AuthConfig>();
    assert!(bad_prefix.is_err());
}

#[test]
fn with_redis_and_backend_require_redis_plugin_and_are_shared() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let plugin = AuthPlugin::new().with_redis(super::accepting());
    let err = plugin
        .check_config(&probe)
        .expect_err("with_redis must fail without RedisPlugin")
        .to_string();
    assert!(err.contains("RedisPlugin"), "{err}");

    let surfaces = plugin.process_local_surfaces(&probe).unwrap();
    assert!(
        !surfaces
            .iter()
            .any(|u| u.surface == ProcessLocalSurface::Auth),
        "RedisAuthStore must not report ProcessLocalSurface::Auth"
    );

    let valkey_cfg = ConfigLoader::testing()
        .with_override("auth.backend", "valkey")
        .unwrap()
        .load()
        .unwrap();
    let valkey_probe = ProcessLocalProbe::new(valkey_cfg, Vec::new());
    let err = AuthPlugin::new()
        .with_backend(super::accepting())
        .check_config(&valkey_probe)
        .expect_err("auth.backend = valkey must fail without RedisPlugin")
        .to_string();
    assert!(err.contains("RedisPlugin"), "{err}");
}

#[test]
fn subject_and_lock_keys_share_slot_even_with_special_chars() {
    let cases = [
        ("kxed", "user", "alice"),
        ("app{evil}", "ns{bad}", "user{tag}%25:1"),
        ("app{}empty", "ns{}empty", "bob{}%"),
        ("pre%7Btag%7D", "guard%25", "charlie"),
    ];
    for (prefix, ns, subject) in cases {
        let sub = subject_key(prefix, ns, subject);
        let lck = lock_key(prefix, ns, subject);
        assert!(is_same_slot(&[&sub, &lck]), "sub={sub} lck={lck}");
        let tag_start = sub.find('{').expect("hash tag start");
        let tag_end = sub[tag_start + 1..].find('}').expect("hash tag end");
        assert!(
            sub[tag_start + 1..tag_start + 1 + tag_end].starts_with("sub:"),
            "prefix/ns must not hijack hash tag: {sub}"
        );
    }
    let slots: BTreeSet<u16> = (0..64)
        .map(|i| key_slot(&subject_key("kxed", "user", &format!("subject-{i}"))))
        .collect();
    assert!(
        slots.len() >= 32,
        "subjects must shard across slots: {}",
        slots.len()
    );
}

#[test]
fn record_key_escapes_braces_and_shards_across_slots() {
    let raw = record_key("app{1}", "ns{2}", "id{3}%25");
    assert!(!raw.contains('{') && !raw.contains('}'), "{raw}");
    assert_ne!(
        record_key("kxed", "user", "a{b}"),
        record_key("kxed", "user", "a%7Bb%7D")
    );
    let slots: BTreeSet<u16> = (0..64)
        .map(|i| key_slot(&record_key("kxed", "user", &format!("sess-{i:032x}"))))
        .collect();
    assert!(
        slots.len() >= 32,
        "records must shard across slots: {}",
        slots.len()
    );
}

#[test]
fn group_keys_by_slot_groups_and_preserves_indices() {
    let keys = vec![
        subject_key("kxed", "user", "alice"),
        record_key("kxed", "user", "sess-1"),
        lock_key("kxed", "user", "alice"),
        record_key("kxed", "user", "sess-2"),
        record_key("kxed", "user", "sess-1"),
    ];
    let groups = group_keys_by_slot(&keys);
    assert!(groups.len() >= 2);
    let alice_slot = key_slot(&keys[0]);
    assert_eq!(groups[&alice_slot], vec![0, 2]);
    let mut seen = Vec::new();
    for (slot, indices) in &groups {
        for &idx in indices {
            assert_eq!(key_slot(&keys[idx]), *slot);
            seen.push(idx);
        }
    }
    seen.sort_unstable();
    assert_eq!(seen, vec![0, 1, 2, 3, 4]);
}
