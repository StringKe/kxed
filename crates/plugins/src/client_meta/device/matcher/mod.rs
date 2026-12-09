//! 纯函数设备匹配引擎：先截断 UA 防 ReDoS，再按 Bot -> App -> OS -> Browser -> Device -> Client Hints 顺序解析。

mod hints;

use crate::client_meta::device::client_hints::ClientHints;
use crate::client_meta::device::model::{DeviceInfo, DeviceKind};
use crate::client_meta::device::rules::{expand_template, CompiledRuleSet};
use kxed_utils::text::truncate_bytes;

/// 按最大字节上限安全截断 UA 后，结合预编译规则集与 Client Hints 产出完整设备画像。
pub(crate) fn match_device(
    rules: &CompiledRuleSet,
    raw_ua: &str,
    client_hints: &ClientHints,
    max_ua_bytes: usize,
) -> DeviceInfo {
    let ua = truncate_bytes(raw_ua, max_ua_bytes);
    if ua.trim().is_empty() && client_hints.is_empty() {
        return DeviceInfo::default();
    }
    if let Some(bot_name) = match_bot(rules, ua) {
        return DeviceInfo {
            device_type: DeviceKind::Bot,
            is_bot: true,
            bot_name: Some(bot_name),
            ..DeviceInfo::default()
        };
    }
    let mut info = DeviceInfo::default();
    apply_app(rules, ua, &mut info);
    apply_os(rules, ua, &mut info);
    apply_browser(rules, ua, &mut info);
    apply_device(rules, ua, &mut info);
    infer_device_type_from_ua(ua, &mut info);
    if !client_hints.is_empty() {
        hints::merge_client_hints(rules, client_hints, &mut info);
    }
    if matches!(
        info.device_type,
        DeviceKind::Smartphone | DeviceKind::Tablet | DeviceKind::Wearable
    ) {
        info.is_mobile = true;
    }
    info
}

fn match_bot(rules: &CompiledRuleSet, ua: &str) -> Option<String> {
    if ua.is_empty() {
        return None;
    }
    for rule in &rules.bots {
        if let Some(captures) = rule.regex.captures(ua) {
            let name = expand_template(&rule.name, &captures);
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn apply_app(rules: &CompiledRuleSet, ua: &str, info: &mut DeviceInfo) {
    if ua.is_empty() {
        return;
    }
    for rule in &rules.apps {
        if let Some(captures) = rule.regex.captures(ua) {
            let name = expand_template(&rule.name, &captures);
            if !name.trim().is_empty() {
                info.app_name = Some(name.trim().to_owned());
                info.is_webview = true;
                return;
            }
        }
    }
    if ua.contains("; wv)") || ua.contains("; wv;") || ua.contains("WebView") {
        info.is_webview = true;
        return;
    }
    let is_ios_webview = ua.contains("AppleWebKit/")
        && ua.contains("Mobile/")
        && (ua.contains("iPhone") || ua.contains("iPad") || ua.contains("iPod"))
        && !ua.contains("Safari/")
        && !ua.contains("CriOS/")
        && !ua.contains("FxiOS/")
        && !ua.contains("EdgiOS/")
        && !ua.contains("OPiOS/");
    if is_ios_webview {
        info.is_webview = true;
    }
}

fn apply_os(rules: &CompiledRuleSet, ua: &str, info: &mut DeviceInfo) {
    if ua.is_empty() {
        return;
    }
    for rule in &rules.oss {
        if let Some(captures) = rule.regex.captures(ua) {
            info.os_name = Some(rule.name.clone());
            info.os_version = rule
                .version
                .as_deref()
                .map(|template| normalize_version(&expand_template(template, &captures)))
                .filter(|value| !value.is_empty());
            return;
        }
    }
}

fn apply_browser(rules: &CompiledRuleSet, ua: &str, info: &mut DeviceInfo) {
    if ua.is_empty() {
        return;
    }
    for rule in &rules.browsers {
        if let Some(captures) = rule.regex.captures(ua) {
            info.browser_name = Some(rule.name.clone());
            info.browser_version = rule
                .version
                .as_deref()
                .map(|template| normalize_version(&expand_template(template, &captures)))
                .filter(|value| !value.is_empty());
            info.engine = rule.engine.clone();
            break;
        }
    }
    if ua.contains("ArkWeb/") {
        info.engine = Some("ArkWeb".to_owned());
    } else if info.engine.is_none() {
        if ua.contains("AppleWebKit/") {
            info.engine = Some("WebKit".to_owned());
        } else if ua.contains("Gecko/") {
            info.engine = Some("Gecko".to_owned());
        } else if ua.contains("Trident/") {
            info.engine = Some("Trident".to_owned());
        }
    }
}

fn apply_device(rules: &CompiledRuleSet, text: &str, info: &mut DeviceInfo) {
    if let Some((brand, model, kind)) = match_device_target(rules, text) {
        if brand.is_some() {
            info.brand = brand;
        }
        if model.is_some() {
            info.model = model;
        }
        if let Some(kind) = kind {
            info.device_type = kind;
        }
    }
}

pub(super) fn match_device_target(
    rules: &CompiledRuleSet,
    text: &str,
) -> Option<(Option<String>, Option<String>, Option<DeviceKind>)> {
    if text.is_empty() {
        return None;
    }
    for group in &rules.brand_groups {
        let Some(group_caps) = group.regex.captures(text) else {
            continue;
        };
        for sub in &group.models {
            if let Some(caps) = sub.regex.captures(text) {
                let model = clean_model(&expand_template(&sub.model, &caps));
                return Some((
                    Some(group.brand.clone()),
                    model,
                    sub.device.or(group.device),
                ));
            }
        }
        let model = group
            .model
            .as_deref()
            .and_then(|template| clean_model(&expand_template(template, &group_caps)));
        return Some((Some(group.brand.clone()), model, group.device));
    }
    for rule in &rules.devices {
        if let Some(captures) = rule.regex.captures(text) {
            let model = rule
                .model
                .as_deref()
                .and_then(|template| clean_model(&expand_template(template, &captures)));
            return Some((rule.brand.clone(), model, rule.device));
        }
    }
    None
}

fn infer_device_type_from_ua(ua: &str, info: &mut DeviceInfo) {
    if info.device_type != DeviceKind::Unknown {
        return;
    }
    let has_mobile = ua.contains("Mobile") || ua.contains("Phone");
    let has_tablet = ua.contains("Tablet") || ua.contains("Pad");
    match info.os_name.as_deref() {
        Some("iPadOS") => info.device_type = DeviceKind::Tablet,
        Some("iOS") => info.device_type = DeviceKind::Smartphone,
        Some("Android") => {
            info.device_type = if has_mobile && !has_tablet {
                DeviceKind::Smartphone
            } else {
                DeviceKind::Tablet
            };
        }
        Some("HarmonyOS") => {
            info.device_type = if has_tablet {
                DeviceKind::Tablet
            } else if ua.contains("PC") {
                DeviceKind::Desktop
            } else {
                DeviceKind::Smartphone
            };
        }
        Some("Windows" | "macOS" | "Linux" | "ChromeOS") => {
            info.device_type = DeviceKind::Desktop;
        }
        _ if has_tablet => info.device_type = DeviceKind::Tablet,
        _ if has_mobile => info.device_type = DeviceKind::Smartphone,
        _ => {}
    }
}

fn normalize_version(raw: &str) -> String {
    raw.trim().replace('_', ".")
}

pub(super) fn clean_model(raw: &str) -> Option<String> {
    let before_build = raw.split(" Build").next().unwrap_or(raw);
    let cleaned = before_build
        .trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, ';' | ')' | '/' | '-' | '_'));
    if cleaned.is_empty() || cleaned == "K" {
        None
    } else {
        Some(cleaned.to_owned())
    }
}
