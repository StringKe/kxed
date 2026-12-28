//! `device-update` 后台热更新测试：用 `HttpFake` 模拟正常热更新、ETag 304、SHA-256 校验，以及收到损坏规则时保留当前规则。

use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_plugins::client_meta::{ClientMetaPlugin, DeviceDetector, DeviceKind};
use kxed_plugins::http_client::{FakeResponse, HttpClientPlugin, HttpFake, Method};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(5);
const MIRROR_URL: &str = "https://rules.example.com/device-rules.json";

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    const_hex::encode(hasher.finalize())
}

#[tokio::test]
async fn valid_remote_snapshot_reloads_atomically_clears_cache_persists_and_honors_etag() {
    let dir = tempfile::tempdir().unwrap();
    let rules_path = dir.path().join("rules.json");
    let initial = serde_json::json!({
        "version": "v1",
        "apps": [
            { "regex": "OldApp/", "name": "OldApp" }
        ]
    });
    std::fs::write(&rules_path, initial.to_string()).unwrap();

    let updated = serde_json::json!({
        "version": "v2",
        "apps": [
            { "regex": "FreshApp/", "name": "FreshApp" }
        ],
        "devices": [
            { "regex": "NOVA-X9", "brand": "Nova", "model": "X9", "device": "smartphone" }
        ]
    });
    let updated_text = updated.to_string();
    let expected_digest = sha256_hex(updated_text.as_bytes());
    let hits = Arc::new(AtomicUsize::new(0));
    let saw_etag = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let saw_etag_clone = saw_etag.clone();

    let fake = HttpFake::new().route(Method::GET, MIRROR_URL, move |request| {
        hits_clone.fetch_add(1, Ordering::SeqCst);
        if request.header("if-none-match") == Some("\"rules-v2\"") {
            saw_etag_clone.fetch_add(1, Ordering::SeqCst);
            return FakeResponse::status(304);
        }
        FakeResponse::text(updated_text.clone()).header("etag", "\"rules-v2\"")
    });

    let mut running = PluginHarness::new()
        .state(fake.clone())
        .config_override("client_meta.device.rules_path", &rules_path)
        .config_override("client_meta.device.update.url", MIRROR_URL)
        .config_override("client_meta.device.update.interval", "10ms")
        .config_override("client_meta.device.update.sha256", &expected_digest)
        .plugin(HttpClientPlugin::new())
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();

    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(detector.snapshot_version().as_deref(), Some("v1"));
    // 预热 LRU 缓存，后续热更新成功后必须自动清空旧缓存。
    let _ = detector.detect_user_agent(
        "Mozilla/5.0 (Linux; Android 14; NOVA-X9) AppleWebKit/537.36 Mobile Safari/537.36 FreshApp/1.0",
    );
    assert_eq!(detector.cache_len(), 1);

    tokio::time::timeout(EVENT_LIMIT, async {
        while detector.snapshot_version().as_deref() != Some("v2") {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("remote rules snapshot should be reloaded atomically");

    // 确认二次轮询携带了 If-None-Match 并命中 304。
    tokio::time::timeout(EVENT_LIMIT, async {
        while saw_etag.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("subsequent update poll should send If-None-Match and receive 304");

    assert_eq!(
        detector.cache_len(),
        0,
        "304 must not repopulate or corrupt cleared cache"
    );
    let info = detector.detect_user_agent(
        "Mozilla/5.0 (Linux; Android 14; NOVA-X9) AppleWebKit/537.36 Mobile Safari/537.36 FreshApp/1.0",
    );
    assert_eq!(info.brand.as_deref(), Some("Nova"));
    assert_eq!(info.model.as_deref(), Some("X9"));
    assert_eq!(info.device_type, DeviceKind::Smartphone);
    assert_eq!(info.app_name.as_deref(), Some("FreshApp"));
    assert!(info.is_webview);

    let persisted = std::fs::read_to_string(&rules_path).unwrap();
    assert!(
        persisted.contains("\"v2\""),
        "rules_path should be atomically persisted"
    );

    drop(detector);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn corrupted_remote_rules_or_digest_mismatch_keep_current_rules_alive() {
    let dir = tempfile::tempdir().unwrap();
    let rules_path = dir.path().join("stable.json");
    let stable = serde_json::json!({
        "version": "stable-v1",
        "apps": [
            { "regex": "StableApp/", "name": "StableApp" }
        ]
    });
    let stable_bytes = stable.to_string();
    std::fs::write(&rules_path, &stable_bytes).unwrap();

    let bad_replies = [
        ("invalid json", FakeResponse::text("{not-json"), None),
        (
            "invalid regex",
            FakeResponse::text(r#"{"version":"bad","bots":[{"regex":"[unclosed","name":"Bad"}]}"#),
            None,
        ),
        (
            "empty snapshot",
            FakeResponse::text(r#"{"version":"empty"}"#),
            None,
        ),
        ("http 503", FakeResponse::status(503), None),
        (
            "digest mismatch",
            FakeResponse::text(
                r#"{"version":"tampered","apps":[{"regex":"Evil/","name":"Evil"}]}"#,
            ),
            Some("0".repeat(64)),
        ),
        (
            "exceeds max_rules_bytes",
            FakeResponse::text(format!(
                r#"{{"version":"huge","apps":[{{"regex":"{}","name":"Big"}}]}}"#,
                "x".repeat(2_048)
            )),
            None,
        ),
    ];

    for (label, reply, digest_override) in bad_replies {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let fake = HttpFake::new().route(Method::GET, MIRROR_URL, move |_| {
            hits_clone.fetch_add(1, Ordering::SeqCst);
            reply.clone()
        });

        let mut harness = PluginHarness::new()
            .state(fake)
            .config_override("client_meta.device.rules_path", &rules_path)
            .config_override("client_meta.device.update.url", MIRROR_URL)
            .config_override("client_meta.device.update.interval", "10ms")
            .config_override("client_meta.device.update.max_rules_bytes", "1024")
            .plugin(HttpClientPlugin::new())
            .plugin(ClientMetaPlugin::new());
        if let Some(digest) = digest_override {
            harness = harness.config_override("client_meta.device.update.sha256", digest);
        }

        let mut running = harness.boot().await.unwrap();
        tokio::time::timeout(EVENT_LIMIT, async {
            while hits.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("updater should keep polling despite rejected responses");

        let detector = running.require_state::<DeviceDetector>().unwrap();
        assert_eq!(
            detector.snapshot_version().as_deref(),
            Some("stable-v1"),
            "case {label} must keep current rules"
        );
        let info = detector.detect_user_agent(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) Mobile/15E148 StableApp/1.0",
        );
        assert_eq!(info.app_name.as_deref(), Some("StableApp"), "case {label}");
        drop(detector);
        running.shutdown().await.unwrap();

        assert_eq!(
            std::fs::read_to_string(&rules_path).unwrap(),
            stable_bytes,
            "case {label} must not modify persisted rules on disk"
        );
    }
}

#[tokio::test]
async fn memory_only_update_reloads_without_local_rules_path() {
    let remote = serde_json::json!({
        "version": "mem-v3",
        "bots": [
            { "regex": "SyntheticProbe/", "name": "SyntheticProbe" }
        ]
    });
    let payload = remote.to_string();
    let fake = HttpFake::new().route(Method::GET, MIRROR_URL, move |_| {
        FakeResponse::text(payload.clone())
    });

    let mut running = PluginHarness::new()
        .state(fake)
        .config_override("client_meta.device.update.url", MIRROR_URL)
        .config_override("client_meta.device.update.interval", "10ms")
        .plugin(HttpClientPlugin::new())
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();

    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(detector.snapshot_version().as_deref(), Some("builtin"));

    tokio::time::timeout(EVENT_LIMIT, async {
        while detector.snapshot_version().as_deref() != Some("mem-v3") {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("memory-only remote rules update should apply");

    let info = detector.detect_user_agent("SyntheticProbe/2.0");
    assert!(info.is_bot);
    assert_eq!(info.bot_name.as_deref(), Some("SyntheticProbe"));
    drop(detector);
    running.shutdown().await.unwrap();
}
