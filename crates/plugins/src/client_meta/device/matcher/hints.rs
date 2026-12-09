//! 将现代浏览器 `Sec-CH-UA*` Client Hints 融合到设备画像，优先覆盖冻结 UA 中的浏览器版本、平台版本与真实型号。

use super::{clean_model, match_device_target};
use crate::client_meta::device::client_hints::{BrandVersion, ClientHints};
use crate::client_meta::device::model::{DeviceInfo, DeviceKind};
use crate::client_meta::device::rules::CompiledRuleSet;

pub(super) fn merge_client_hints(
    rules: &CompiledRuleSet,
    hints: &ClientHints,
    info: &mut DeviceInfo,
) {
    merge_browser_hints(hints, info);
    merge_platform_hints(hints, info);
    merge_model_hints(rules, hints, info);
    if let Some(mobile) = hints.mobile {
        if mobile {
            info.is_mobile = true;
            if matches!(info.device_type, DeviceKind::Unknown | DeviceKind::Desktop) {
                info.device_type = DeviceKind::Smartphone;
            }
        } else if info.device_type == DeviceKind::Unknown {
            info.device_type = match info.os_name.as_deref() {
                Some("Android") => DeviceKind::Tablet,
                Some("Windows" | "macOS" | "Linux" | "ChromeOS") => DeviceKind::Desktop,
                _ => DeviceKind::Unknown,
            };
        }
    }
}

fn merge_browser_hints(hints: &ClientHints, info: &mut DeviceInfo) {
    let source = if !hints.full_version_list.is_empty() {
        &hints.full_version_list
    } else {
        &hints.brands
    };
    let Some((brand, version, is_generic_chromium)) = select_hint_browser(source) else {
        return;
    };
    if brand == "Android WebView" {
        info.is_webview = true;
        if info.browser_name.is_none() {
            info.browser_name = Some("Chrome WebView".to_owned());
        }
        if !version.is_empty() {
            info.browser_version = Some(version);
        }
        if info.engine.is_none() {
            info.engine = Some("Blink".to_owned());
        }
        return;
    }
    let keep_specific_ua_browser = is_generic_chromium
        && info
            .browser_name
            .as_deref()
            .is_some_and(|name| !matches!(name, "Chrome" | "Chromium"));
    if !keep_specific_ua_browser {
        info.browser_name = Some(brand);
        if !version.is_empty() {
            info.browser_version = Some(version);
        }
        if info.engine.is_none() {
            info.engine = Some("Blink".to_owned());
        }
    }
}

fn select_hint_browser(list: &[BrandVersion]) -> Option<(String, String, bool)> {
    let mut chromium_fallback: Option<(String, String)> = None;
    for item in list {
        if is_grease_brand(&item.brand) {
            continue;
        }
        let normalized = normalize_hint_brand(&item.brand);
        if normalized == "Chromium" {
            if chromium_fallback.is_none() {
                chromium_fallback = Some((normalized, item.version.clone()));
            }
            continue;
        }
        return Some((normalized, item.version.clone(), false));
    }
    chromium_fallback.map(|(brand, version)| (brand, version, true))
}

fn is_grease_brand(brand: &str) -> bool {
    let lower = brand.to_ascii_lowercase();
    lower.contains("not") && lower.contains("brand")
}

fn normalize_hint_brand(brand: &str) -> String {
    match brand.trim() {
        "Google Chrome" => "Chrome".to_owned(),
        "Microsoft Edge" => "Edge".to_owned(),
        "Opera" => "Opera".to_owned(),
        "Brave" => "Brave".to_owned(),
        "Vivaldi" => "Vivaldi".to_owned(),
        "Samsung Internet" => "Samsung Internet".to_owned(),
        "Huawei Browser" => "Huawei Browser".to_owned(),
        "Chromium" => "Chromium".to_owned(),
        other => other.to_owned(),
    }
}

fn merge_platform_hints(hints: &ClientHints, info: &mut DeviceInfo) {
    if let Some(platform) = &hints.platform {
        let normalized = normalize_platform(platform);
        let keep_more_specific = matches!(
            (info.os_name.as_deref(), normalized.as_str()),
            (Some("HarmonyOS"), "Android" | "Linux") | (Some("iPadOS"), "macOS" | "iOS")
        );
        if !keep_more_specific {
            info.os_name = Some(normalized);
        }
    }
    if let Some(version) = &hints.platform_version {
        let trimmed = version.trim();
        if !trimmed.is_empty() {
            if info.os_name.as_deref() == Some("Windows") {
                if let Some(windows_ver) = map_windows_platform_version(trimmed) {
                    info.os_version = Some(windows_ver.to_owned());
                }
            } else {
                info.os_version = Some(trimmed.to_owned());
            }
        }
    }
}

fn merge_model_hints(rules: &CompiledRuleSet, hints: &ClientHints, info: &mut DeviceInfo) {
    let Some(raw_model) = &hints.model else {
        return;
    };
    let Some(model) = clean_model(raw_model) else {
        return;
    };
    info.model = Some(model.clone());
    if let Some((brand, _, kind)) = match_device_target(rules, &model) {
        if brand.is_some() {
            info.brand = brand;
        }
        if let Some(kind) = kind {
            info.device_type = kind;
        }
    }
}

fn normalize_platform(platform: &str) -> String {
    match platform.trim().to_ascii_lowercase().as_str() {
        "windows" => "Windows".to_owned(),
        "macos" => "macOS".to_owned(),
        "android" => "Android".to_owned(),
        "ios" => "iOS".to_owned(),
        "chrome os" | "chromeos" => "ChromeOS".to_owned(),
        "linux" => "Linux".to_owned(),
        "harmonyos" | "openharmony" => "HarmonyOS".to_owned(),
        _ => platform.trim().to_owned(),
    }
}

fn map_windows_platform_version(version: &str) -> Option<&'static str> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    if major >= 13 {
        Some("11")
    } else if major >= 1 {
        Some("10")
    } else {
        match minor {
            3 => Some("8.1"),
            2 => Some("8"),
            1 => Some("7"),
            _ => None,
        }
    }
}
