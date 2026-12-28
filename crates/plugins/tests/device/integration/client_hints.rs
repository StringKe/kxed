//! 测试 `Sec-CH-UA*` Client Hints 覆盖冻结 UA，以及超长 UA 按字节上限截断且不切断 UTF-8 字符。

use kxed_core::http::{HeaderMap, HeaderValue};
use kxed_core::testing::PluginHarness;
use kxed_plugins::client_meta::{ClientHints, ClientMetaPlugin, DeviceDetector, DeviceKind};

#[test]
fn client_hints_override_frozen_desktop_chrome_and_windows_11_version() {
    let detector = DeviceDetector::builtin();
    let mut headers = HeaderMap::new();
    headers.insert(
        "user-agent",
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
        ),
    );
    headers.insert(
        "sec-ch-ua",
        HeaderValue::from_static(
            "\"Not-A.Brand\";v=\"99\", \"Chromium\";v=\"124\", \"Google Chrome\";v=\"124\"",
        ),
    );
    headers.insert(
        "sec-ch-ua-full-version-list",
        HeaderValue::from_static(
            "\"Not-A.Brand\";v=\"99.0.0.0\", \"Chromium\";v=\"124.0.6367.207\", \"Google Chrome\";v=\"124.0.6367.207\"",
        ),
    );
    headers.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
    headers.insert(
        "sec-ch-ua-platform",
        HeaderValue::from_static("\"Windows\""),
    );
    headers.insert(
        "sec-ch-ua-platform-version",
        HeaderValue::from_static("\"15.0.0\""),
    );

    let info = detector.detect_headers(&headers);
    assert_eq!(info.device_type, DeviceKind::Desktop);
    assert_eq!(info.os_name.as_deref(), Some("Windows"));
    assert_eq!(info.os_version.as_deref(), Some("11"));
    assert_eq!(info.browser_name.as_deref(), Some("Chrome"));
    assert_eq!(info.browser_version.as_deref(), Some("124.0.6367.207"));
    assert!(!info.is_mobile);
}

#[test]
fn client_hints_recover_real_model_brand_and_os_from_frozen_android_ua() {
    let detector = DeviceDetector::builtin();
    let frozen_ua = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";

    let without_hints = detector.detect_user_agent(frozen_ua);
    assert_eq!(without_hints.os_name.as_deref(), Some("Android"));
    assert_eq!(without_hints.os_version.as_deref(), Some("10"));
    assert_eq!(
        without_hints.model, None,
        "placeholder K must not leak as a real model"
    );
    assert_eq!(without_hints.brand, None);

    let mut headers = HeaderMap::new();
    headers.insert("user-agent", HeaderValue::from_static(frozen_ua));
    headers.insert(
        "sec-ch-ua-full-version-list",
        HeaderValue::from_static(
            "\"Not/A)Brand\";v=\"8.0.0.0\", \"Chromium\";v=\"126.0.6478.122\", \"Google Chrome\";v=\"126.0.6478.122\"",
        ),
    );
    headers.insert("sec-ch-ua-mobile", HeaderValue::from_static("?1"));
    headers.insert(
        "sec-ch-ua-platform",
        HeaderValue::from_static("\"Android\""),
    );
    headers.insert(
        "sec-ch-ua-platform-version",
        HeaderValue::from_static("\"14.0.0\""),
    );
    headers.insert(
        "sec-ch-ua-model",
        HeaderValue::from_static("\"23116PN5BC\""),
    );

    let with_hints = detector.detect_headers(&headers);
    assert_eq!(with_hints.device_type, DeviceKind::Smartphone);
    assert_eq!(with_hints.brand.as_deref(), Some("Xiaomi"));
    assert_eq!(with_hints.model.as_deref(), Some("23116PN5BC"));
    assert_eq!(with_hints.os_name.as_deref(), Some("Android"));
    assert_eq!(with_hints.os_version.as_deref(), Some("14.0.0"));
    assert_eq!(with_hints.browser_name.as_deref(), Some("Chrome"));
    assert_eq!(
        with_hints.browser_version.as_deref(),
        Some("126.0.6478.122")
    );
    assert!(with_hints.is_mobile);
}

#[test]
fn client_hints_select_edge_over_chromium_and_ignore_grease() {
    let detector = DeviceDetector::builtin();
    let mut headers = HeaderMap::new();
    headers.insert(
        "user-agent",
        HeaderValue::from_static(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36 Edg/125.0.0.0",
        ),
    );
    headers.insert(
        "sec-ch-ua-full-version-list",
        HeaderValue::from_static(
            "\"Not.A/Brand\";v=\"24.0.0.0\", \"Chromium\";v=\"125.0.6422.112\", \"Microsoft Edge\";v=\"125.0.2535.67\"",
        ),
    );
    headers.insert("sec-ch-ua-platform", HeaderValue::from_static("\"macOS\""));
    headers.insert(
        "sec-ch-ua-platform-version",
        HeaderValue::from_static("\"14.5.0\""),
    );

    let hints = ClientHints::from_headers(&headers);
    assert_eq!(hints.full_version_list.len(), 3);
    assert_eq!(hints.platform.as_deref(), Some("macOS"));

    let info = detector.detect_headers(&headers);
    assert_eq!(info.browser_name.as_deref(), Some("Edge"));
    assert_eq!(info.browser_version.as_deref(), Some("125.0.2535.67"));
    assert_eq!(info.os_name.as_deref(), Some("macOS"));
    assert_eq!(info.os_version.as_deref(), Some("14.5.0"));
}

#[tokio::test]
async fn overlong_user_agent_is_truncated_safely_at_utf8_boundary() {
    let mut running = PluginHarness::new()
        .config_override("client_meta.device.max_ua_bytes", "64")
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    let detector = running.require_state::<DeviceDetector>().unwrap();
    assert_eq!(detector.max_ua_bytes(), 64);

    // 前 64 字节为多字节中文与 Chrome 标识，尾部追加的 Googlebot 超出截断上限后不会被匹配到。
    let overlong = format!(
        "Mozilla/5.0 (Windows NT 10.0) {} Googlebot/2.1",
        "中".repeat(40)
    );
    let info = detector.detect_user_agent(&overlong);
    assert!(
        !info.is_bot,
        "suffix beyond max_ua_bytes must be truncated before matching"
    );
    assert_eq!(info.os_name.as_deref(), Some("Windows"));
    drop(detector);
    running.shutdown().await.unwrap();
}

#[test]
fn client_hints_parse_escaped_quotes_and_windows_10_platform_versions() {
    let detector = DeviceDetector::builtin();
    let mut headers = HeaderMap::new();
    headers.insert(
        "sec-ch-ua",
        HeaderValue::from_static(r#""Not\"A;Brand";v="99", "Google Chrome";v="126""#),
    );
    headers.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
    headers.insert(
        "sec-ch-ua-platform",
        HeaderValue::from_static("\"Windows\""),
    );
    headers.insert(
        "sec-ch-ua-platform-version",
        HeaderValue::from_static("\"10.0.0\""),
    );

    let hints = ClientHints::from_headers(&headers);
    assert_eq!(hints.brands.len(), 2);
    assert_eq!(hints.brands[0].brand, "Not\"A;Brand");
    assert_eq!(hints.mobile, Some(false));

    let info = detector.detect_headers(&headers);
    assert_eq!(info.device_type, DeviceKind::Desktop);
    assert_eq!(info.os_name.as_deref(), Some("Windows"));
    assert_eq!(info.os_version.as_deref(), Some("10"));
    assert_eq!(info.browser_name.as_deref(), Some("Chrome"));
    assert_eq!(info.browser_version.as_deref(), Some("126"));
}
