//! 主流桌面/移动端、国产手机品牌、App WebView 与爬虫 Bot 识别契约测试。

use kxed_plugins::client_meta::{DeviceDetector, DeviceKind};

#[test]
fn detects_desktop_browsers_and_operating_systems() {
    let detector = DeviceDetector::builtin();

    let win_chrome = detector.detect_user_agent(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
    );
    assert_eq!(win_chrome.device_type, DeviceKind::Desktop);
    assert_eq!(win_chrome.os_name.as_deref(), Some("Windows"));
    assert_eq!(win_chrome.os_version.as_deref(), Some("10"));
    assert_eq!(win_chrome.browser_name.as_deref(), Some("Chrome"));
    assert_eq!(win_chrome.browser_version.as_deref(), Some("126.0.0.0"));
    assert_eq!(win_chrome.engine.as_deref(), Some("Blink"));
    assert!(!win_chrome.is_mobile);
    assert!(!win_chrome.is_bot);

    let mac_safari = detector.detect_user_agent(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15",
    );
    assert_eq!(mac_safari.device_type, DeviceKind::Desktop);
    assert_eq!(mac_safari.brand.as_deref(), Some("Apple"));
    assert_eq!(mac_safari.os_name.as_deref(), Some("macOS"));
    assert_eq!(mac_safari.os_version.as_deref(), Some("10.15.7"));
    assert_eq!(mac_safari.browser_name.as_deref(), Some("Safari"));
    assert_eq!(mac_safari.browser_version.as_deref(), Some("17.5"));
    assert_eq!(mac_safari.engine.as_deref(), Some("WebKit"));

    let linux_firefox = detector.detect_user_agent(
        "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:127.0) Gecko/20100101 Firefox/127.0",
    );
    assert_eq!(linux_firefox.device_type, DeviceKind::Desktop);
    assert_eq!(linux_firefox.os_name.as_deref(), Some("Linux"));
    assert_eq!(linux_firefox.browser_name.as_deref(), Some("Firefox"));
    assert_eq!(linux_firefox.browser_version.as_deref(), Some("127.0"));
    assert_eq!(linux_firefox.engine.as_deref(), Some("Gecko"));

    let win_edge = detector.detect_user_agent(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36 Edg/126.0.2592.68",
    );
    assert_eq!(win_edge.browser_name.as_deref(), Some("Edge"));
    assert_eq!(win_edge.browser_version.as_deref(), Some("126.0.2592.68"));
}

#[test]
fn detects_ios_ipados_harmonyos_and_special_device_kinds() {
    let detector = DeviceDetector::builtin();

    let iphone = detector.detect_user_agent(
        "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1",
    );
    assert_eq!(iphone.device_type, DeviceKind::Smartphone);
    assert_eq!(iphone.brand.as_deref(), Some("Apple"));
    assert_eq!(iphone.model.as_deref(), Some("iPhone"));
    assert_eq!(iphone.os_name.as_deref(), Some("iOS"));
    assert_eq!(iphone.os_version.as_deref(), Some("17.5.1"));
    assert!(iphone.is_mobile);

    let ipad = detector.detect_user_agent(
        "Mozilla/5.0 (iPad; CPU OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1",
    );
    assert_eq!(ipad.device_type, DeviceKind::Tablet);
    assert_eq!(ipad.brand.as_deref(), Some("Apple"));
    assert_eq!(ipad.os_name.as_deref(), Some("iPadOS"));
    assert_eq!(ipad.os_version.as_deref(), Some("17.4"));
    assert!(ipad.is_mobile);

    let harmony = detector.detect_user_agent(
        "Mozilla/5.0 (Phone; OpenHarmony 5.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/114.0.0.0 Safari/537.36 ArkWeb/4.1.6.1 Mobile HuaweiBrowser/5.0.3.351",
    );
    assert_eq!(harmony.device_type, DeviceKind::Smartphone);
    assert_eq!(harmony.os_name.as_deref(), Some("HarmonyOS"));
    assert_eq!(harmony.os_version.as_deref(), Some("5.0"));
    assert_eq!(harmony.browser_name.as_deref(), Some("Huawei Browser"));
    assert_eq!(harmony.engine.as_deref(), Some("ArkWeb"));

    let ps5 = detector
        .detect_user_agent("Mozilla/5.0 (PlayStation; PlayStation 5/2.26) AppleWebKit/605.1.15");
    assert_eq!(ps5.device_type, DeviceKind::Console);
    assert_eq!(ps5.brand.as_deref(), Some("Sony"));

    let tv =
        detector.detect_user_agent("Mozilla/5.0 (SMART-TV; Linux; Tizen 6.5) AppleWebKit/537.36");
    assert_eq!(tv.device_type, DeviceKind::Tv);

    let watch =
        detector.detect_user_agent("Mozilla/5.0 (Linux; Android 13; Wear OS) AppleWebKit/537.36");
    assert_eq!(watch.device_type, DeviceKind::Wearable);
}

#[test]
fn detects_chinese_smartphone_brands_accurately() {
    let detector = DeviceDetector::builtin();
    let cases = [
        (
            "Mozilla/5.0 (Linux; Android 12; HarmonyOS; ALN-AL00; HMSCore 6.13.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/99.0.4844.88 HuaweiBrowser/14.0.5.302 Mobile Safari/537.36",
            "Huawei",
            "ALN-AL00",
            Some("HarmonyOS"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; PGT-AN10 Build/HONORPGT-AN10) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.6099.144 Mobile Safari/537.36",
            "Honor",
            "PGT-AN10",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; U; Android 14; zh-cn; 23116PN5BC Build/UKQ1.230804.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/112.0.5615.136 Mobile Safari/537.36 MiuiBrowser/18.1.912",
            "Xiaomi",
            "23116PN5BC",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; 23113RKC6C Build/UKQ1.230804.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/121.0.0.0 Mobile Safari/537.36",
            "Redmi",
            "23113RKC6C",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; PKA110 Build/UKQ1.230924.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Mobile Safari/537.36 HeyTapBrowser/40.8.32",
            "OPPO",
            "PKA110",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; V2309A Build/UP1A.231005.007) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36 VivoBrowser/15.2.0.0",
            "vivo",
            "V2309A",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; PJD110 Build/UKQ1.230924.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Mobile Safari/537.36",
            "OnePlus",
            "PJD110",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; RMX3888 Build/UKQ1.230924.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Mobile Safari/537.36",
            "Realme",
            "RMX3888",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; MEIZU 21 Build/UKQ1.231003.002) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/121.0.0.0 Mobile Safari/537.36",
            "Meizu",
            "21",
            Some("Android"),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; NX769J Build/UKQ1.230917.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Mobile Safari/537.36",
            "ZTE",
            "NX769J",
            Some("Android"),
        ),
    ];
    for (ua, expected_brand, expected_model, expected_os) in cases {
        let info = detector.detect_user_agent(ua);
        assert_eq!(info.device_type, DeviceKind::Smartphone, "{ua}");
        assert_eq!(info.brand.as_deref(), Some(expected_brand), "{ua}");
        assert_eq!(info.model.as_deref(), Some(expected_model), "{ua}");
        assert_eq!(info.os_name.as_deref(), expected_os, "{ua}");
        assert!(info.is_mobile, "{ua}");
    }
}

#[test]
fn detects_in_app_webviews_and_crawlers_reliably() {
    let detector = DeviceDetector::builtin();
    let app_cases = [
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 MicroMessenger/8.0.49(0x18003137) NetType/WIFI Language/zh_CN",
            "WeChat",
        ),
        (
            "Mozilla/5.0 (Linux; U; Android 14; zh-CN; 23116PN5BC Build/UKQ1.230804.001) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/100.0.4896.58 Mobile Safari/537.36 AlipayDefined(nt:WIFI) AliApp(AP/10.6.10) AlipayClient/10.6.10",
            "Alipay",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 BytedanceWebview/d8a21c6 aweme_290801 JsSdk/2.0",
            "Douyin",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 xhsdiscover/8.34.0",
            "Xiaohongshu",
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; PKA110 Build/UKQ1.230924.001; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/120.0.6099.230 Mobile Safari/537.36 Weibo (OPPO-PKA110__weibo__14.5.2)",
            "Weibo",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_3 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 QQ/9.0.55.606",
            "QQ",
        ),
        (
            "Mozilla/5.0 (Linux; Android 13; V2309A Build/TP1A.220624.014; wv) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/116.0.0.0 Mobile Safari/537.36 DingTalk/7.5.20",
            "DingTalk",
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 Feishu/7.18.6 Lark/7.18.6",
            "Lark",
        ),
    ];
    for (ua, expected_app) in app_cases {
        let info = detector.detect_user_agent(ua);
        assert_eq!(info.app_name.as_deref(), Some(expected_app), "{ua}");
        assert!(info.is_webview, "{ua}");
        assert!(!info.is_bot, "{ua}");
    }

    let bot_cases = [
        (
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Googlebot",
        ),
        (
            "Mozilla/5.0 (compatible; Baiduspider/2.0; +http://www.baidu.com/search/spider.html)",
            "Baiduspider",
        ),
        (
            "Mozilla/5.0 (Linux; Android 5.0) AppleWebKit/537.36 (KHTML, like Gecko) Mobile Safari/537.36 (compatible; Bytespider)",
            "Bytespider",
        ),
        (
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2)",
            "GPTBot",
        ),
        (
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; ClaudeBot/1.0)",
            "ClaudeBot",
        ),
        ("curl/8.7.1", "curl"),
    ];
    for (ua, expected_bot) in bot_cases {
        let info = detector.detect_user_agent(ua);
        assert_eq!(info.device_type, DeviceKind::Bot, "{ua}");
        assert!(info.is_bot, "{ua}");
        assert_eq!(info.bot_name.as_deref(), Some(expected_bot), "{ua}");
    }
}
