//! LRU 缓存命中/淘汰/清空与外部 Matomo 兼容 JSON 规则快照加载校验测试。

use kxed_core::testing::PluginHarness;
use kxed_plugins::client_meta::{
    ClientHints, ClientMetaPlugin, DeviceDetector, DeviceError, DeviceKind, DEFAULT_MAX_RULES_BYTES,
};

#[tokio::test]
async fn lru_cache_bounds_entries_separates_hints_and_clears_on_reload() {
    let mut running = PluginHarness::new()
        .config_override("client_meta.device.cache_capacity", "2")
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(detector.cache_capacity(), 2);
    assert_eq!(detector.cache_len(), 0);

    let ua = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36";
    let h1 = ClientHints::new().with_model("23116PN5BC");
    let h2 = ClientHints::new().with_model("ALN-AL00");
    let h3 = ClientHints::new().with_model("PKA110");

    assert_eq!(detector.detect(ua, &h1).brand.as_deref(), Some("Xiaomi"));
    assert_eq!(detector.cache_len(), 1);
    assert_eq!(detector.detect(ua, &h1).brand.as_deref(), Some("Xiaomi"));
    assert_eq!(detector.cache_len(), 1);
    assert_eq!(detector.detect(ua, &h2).brand.as_deref(), Some("Huawei"));
    assert_eq!(detector.cache_len(), 2);
    // 插入第 3 条不同键时应触发有界 LRU 淘汰，条目数不超过容量上限 2。
    assert_eq!(detector.detect(ua, &h3).brand.as_deref(), Some("OPPO"));
    assert_eq!(detector.cache_len(), 2);

    let custom_snapshot = serde_json::json!({
        "version": "2026.11.01",
        "apps": [
            { "regex": "CustomEnterpriseApp/", "name": "EnterpriseApp" }
        ]
    });
    let summary = detector
        .reload_from_json(custom_snapshot.to_string().as_bytes())
        .unwrap();
    assert_eq!(summary.version.as_deref(), Some("2026.11.01"));
    assert_eq!(
        detector.cache_len(),
        0,
        "reloading rules must flush stale LRU cache"
    );
    assert_eq!(detector.snapshot_version().as_deref(), Some("2026.11.01"));

    let detected = detector.detect_user_agent(
        "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 CustomEnterpriseApp/2.3",
    );
    assert_eq!(detected.app_name.as_deref(), Some("EnterpriseApp"));
    assert!(detected.is_webview);

    drop(detector);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn external_matomo_style_json_rules_load_on_startup_and_prioritize_over_builtin() {
    let dir = tempfile::tempdir().unwrap();
    let rules_path = dir.path().join("matomo_rules.json");
    let snapshot = serde_json::json!({
        "version": "matomo-2026.11",
        "bots": [
            { "regex": "InternalMonitor/", "name": "InternalMonitor", "category": "monitor" }
        ],
        "brands": {
            "AcmePhone": {
                "regex": "ACME-[A-Z0-9]+",
                "device": "smartphone",
                "model": "Generic",
                "models": [
                    { "regex": "ACME-(PRO[0-9]+)", "model": "Pro $1", "device": "smartphone" },
                    { "regex": "ACME-(TAB[0-9]+)", "model": "Tab $1", "device": "tablet" }
                ]
            }
        }
    });
    std::fs::write(&rules_path, snapshot.to_string()).unwrap();

    let mut running = PluginHarness::new()
        .config_override("client_meta.device.rules_path", &rules_path)
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(
        detector.snapshot_version().as_deref(),
        Some("matomo-2026.11")
    );

    let phone = detector.detect_user_agent(
        "Mozilla/5.0 (Linux; Android 14; ACME-PRO9 Build/UP1A) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36",
    );
    assert_eq!(phone.brand.as_deref(), Some("AcmePhone"));
    assert_eq!(phone.model.as_deref(), Some("Pro PRO9"));
    assert_eq!(phone.device_type, DeviceKind::Smartphone);

    let tablet = detector.detect_user_agent(
        "Mozilla/5.0 (Linux; Android 14; ACME-TAB2 Build/UP1A) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36",
    );
    assert_eq!(tablet.brand.as_deref(), Some("AcmePhone"));
    assert_eq!(tablet.model.as_deref(), Some("Tab TAB2"));
    assert_eq!(tablet.device_type, DeviceKind::Tablet);

    let bot = detector.detect_user_agent("InternalMonitor/1.0");
    assert!(bot.is_bot);
    assert_eq!(bot.bot_name.as_deref(), Some("InternalMonitor"));

    // 内置回退默认开启，常见内置规则仍可用。
    let iphone =
        detector.detect_user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)");
    assert_eq!(iphone.brand.as_deref(), Some("Apple"));

    drop(detector);
    running.shutdown().await.unwrap();
}

#[test]
fn invalid_external_rule_snapshots_are_rejected_and_keep_existing_rules_intact() {
    let detector = DeviceDetector::builtin();
    let before_version = detector.snapshot_version();
    let before_count = detector.rule_count();

    let empty = detector.reload_from_json(br#"{"version":"empty"}"#);
    assert!(matches!(empty, Err(DeviceError::InvalidRules(_))));

    let bad_regex = detector
        .reload_from_json(br#"{"version":"bad","bots":[{"regex":"[unclosed","name":"Broken"}]}"#);
    assert!(matches!(bad_regex, Err(DeviceError::InvalidRules(_))));

    let overlong_pattern = "a".repeat(3_000);
    let huge_regex = serde_json::json!({
        "version": "huge",
        "bots": [{ "regex": overlong_pattern, "name": "Huge" }]
    });
    let rejected_huge = detector.reload_from_json(huge_regex.to_string().as_bytes());
    assert!(matches!(rejected_huge, Err(DeviceError::InvalidRules(_))));

    assert_eq!(detector.snapshot_version(), before_version);
    assert_eq!(detector.rule_count(), before_count);
}

#[tokio::test]
async fn zero_cache_capacity_disables_caching_and_builtin_fallback_can_be_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let rules_path = dir.path().join("strict.json");
    let snapshot = serde_json::json!({
        "version": "strict-only",
        "bots": [
            { "regex": "OnlyThisBot/", "name": "OnlyThisBot" }
        ]
    });
    std::fs::write(&rules_path, snapshot.to_string()).unwrap();

    let mut running = PluginHarness::new()
        .config_override("client_meta.device.rules_path", &rules_path)
        .config_override("client_meta.device.cache_capacity", "0")
        .config_override("client_meta.device.builtin_fallback", "false")
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(detector.cache_capacity(), 0);
    assert_eq!(detector.rule_count(), 1);

    let known = detector.detect_user_agent("OnlyThisBot/1.0");
    assert!(known.is_bot);
    assert_eq!(known.bot_name.as_deref(), Some("OnlyThisBot"));

    let fallback_disabled =
        detector.detect_user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X)");
    assert_eq!(fallback_disabled.brand, None);
    assert_eq!(fallback_disabled.os_name, None);
    assert_eq!(detector.cache_len(), 0);

    drop(detector);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn reload_from_json_honors_configured_max_rules_bytes_above_default() {
    let configured_limit = DEFAULT_MAX_RULES_BYTES + 4_096;
    let mut running = PluginHarness::new()
        .config_override(
            "client_meta.device.update.max_rules_bytes",
            configured_limit.to_string(),
        )
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();

    let head = br#"{"version":"oversized-ok","bots":[{"regex":"LargeMirrorBot/","name":"LargeMirrorBot"}]}"#;
    let mut allowed = Vec::with_capacity(DEFAULT_MAX_RULES_BYTES + 256);
    allowed.extend_from_slice(head);
    allowed.resize(DEFAULT_MAX_RULES_BYTES + 256, b' ');
    let summary = detector.reload_from_json(&allowed).unwrap();
    assert_eq!(summary.version.as_deref(), Some("oversized-ok"));
    assert_eq!(
        detector
            .detect_user_agent("LargeMirrorBot/2.0")
            .bot_name
            .as_deref(),
        Some("LargeMirrorBot")
    );

    let mut rejected = Vec::with_capacity(configured_limit + 1);
    rejected.extend_from_slice(head);
    rejected.resize(configured_limit + 1, b' ');
    assert!(matches!(
        detector.reload_from_json(&rejected),
        Err(DeviceError::InvalidRules(_))
    ));
    assert_eq!(detector.snapshot_version().as_deref(), Some("oversized-ok"));

    drop(detector);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn sharded_cache_handles_concurrent_lookups_within_capacity() {
    let mut running = PluginHarness::new()
        .config_override("client_meta.device.cache_capacity", "64")
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();
    let mut handles = Vec::new();
    for worker in 0..8usize {
        let detector = detector.clone();
        handles.push(tokio::spawn(async move {
            let ua = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36";
            let models = [
                ("23116PN5BC", "Xiaomi"),
                ("ALN-AL00", "Huawei"),
                ("PKA110", "OPPO"),
            ];
            for round in 0..64usize {
                let (model, expected) = models[(worker + round) % models.len()];
                let info = detector.detect(ua, &ClientHints::new().with_model(model));
                assert_eq!(info.brand.as_deref(), Some(expected));
            }
        }));
    }
    for handle in handles {
        handle.await.unwrap();
    }
    assert_eq!(detector.cache_len(), 3);
    assert!(detector.cache_len() <= detector.cache_capacity());

    drop(detector);
    running.shutdown().await.unwrap();
}
