use std::collections::BTreeMap;

use crate::delivery::{
    DeliveryManifest, DeliveryRollout, RuntimePlatformAsset, SparkleAppcastOptions, rollout_bucket,
};

#[test]
fn sparkle_appcast_projects_macos_assets_and_escapes_xml() {
    let mut platforms = BTreeMap::new();
    platforms.insert(
        "macos-aarch64".to_owned(),
        RuntimePlatformAsset {
            url: "assets/app-1.2.0-arm64.dmg".to_owned(),
            sha256: Some("abc".to_owned()),
            size_bytes: Some(12_345_678),
            signature: Some("ed25519-sig-base64==".to_owned()),
            patches: BTreeMap::new(),
        },
    );
    platforms.insert(
        "windows-x86_64".to_owned(),
        RuntimePlatformAsset {
            url: "assets/app-1.2.0-win.exe".to_owned(),
            sha256: None,
            size_bytes: Some(9_000_000),
            signature: None,
            patches: BTreeMap::new(),
        },
    );

    let manifest = DeliveryManifest {
        version: "1.2.0".to_owned(),
        build: 2026121601,
        notes: Some("Fix <crash> & improve speed".to_owned()),
        localized_notes: BTreeMap::new(),
        package: None,
        platforms,
        packs: BTreeMap::new(),
        published_at: 1_765_843_200,
    };

    let options = SparkleAppcastOptions::new("Isobay <Beta>")
        .with_base_url("https://updates.example.com/stable")
        .with_minimum_system_version("13.5");
    let xml = manifest
        .to_sparkle_appcast_xml(&options)
        .expect("macos asset should generate appcast");

    assert!(xml.contains("<title>Isobay &lt;Beta&gt;</title>"));
    assert!(xml.contains("<sparkle:version>2026121601</sparkle:version>"));
    assert!(xml.contains("<sparkle:shortVersionString>1.2.0</sparkle:shortVersionString>"));
    assert!(xml.contains("<sparkle:minimumSystemVersion>13.5</sparkle:minimumSystemVersion>"));
    assert!(xml.contains("<description>Fix &lt;crash&gt; &amp; improve speed</description>"));
    assert!(xml.contains("url=\"https://updates.example.com/stable/assets/app-1.2.0-arm64.dmg\""));
    assert!(xml.contains("length=\"12345678\""));
    assert!(xml.contains("sparkle:edSignature=\"ed25519-sig-base64==\""));
    assert!(xml.contains("sparkle:cpu=\"arm64\""));
    assert!(!xml.contains("win.exe"));
}

#[test]
fn delivery_rollout_is_deterministic_monotonic_and_respects_bounds() {
    let never = DeliveryRollout::new(0, "v1.2.0");
    let always = DeliveryRollout::new(100, "v1.2.0");
    let half = DeliveryRollout::new(50, "v1.2.0");
    let quarter = DeliveryRollout::new(25, "v1.2.0");

    let mut half_hits = 0_usize;
    for idx in 0..1_000 {
        let device = format!("dev-{idx:04}");
        assert!(!never.matches(&device));
        assert!(always.matches(&device));
        let bucket = rollout_bucket(&device, "v1.2.0");
        assert!(bucket < 100);
        if quarter.matches(&device) {
            assert!(half.matches(&device));
        }
        if half.matches(&device) {
            half_hits += 1;
        }
    }
    assert!(
        (400..=600).contains(&half_hits),
        "unexpected 50% hit count: {half_hits}"
    );
    assert_eq!(
        half.select("dev-0001", &"new", &"old"),
        if half.matches("dev-0001") {
            &"new"
        } else {
            &"old"
        }
    );
}
