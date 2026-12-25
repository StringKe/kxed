//! 请求流量细分：基于 User-Agent 与预取请求头识别人类访客、广告审核爬虫、链接预览与预取流量。

use kxed_core::http::HeaderMap;
use serde::{Deserialize, Serialize};

const AD_CRAWLER_PATTERNS: &[&str] = &[
    "meta-externalads",
    "meta-externalagent",
    "meta-webindexer",
    "adsbot-google",
    "adsbot-google-mobile",
    "mediapartners-google",
    "google-adwords",
    "bytespider",
    "tiktokbot",
    "adidxbot",
    "kwai-crawler",
    "kuaishou-crawler",
    "applebot",
];

const PREVIEW_BOT_PATTERNS: &[&str] = &[
    "facebookexternalhit",
    "facebookcatalog",
    "facebookbot",
    "whatsapp/",
    "telegrambot",
    "twitterbot",
    "snap url preview",
    "snapchat",
    "slackbot",
    "slack-imgproxy",
    "linkedinbot",
    "discordbot",
    "redditbot",
    "pinterest/",
    "skypeuripreview",
    "embedly",
    "vkshare",
    "flipboard",
    "quora link preview",
    "bingpreview",
    "line-poker",
    "kakaotalk-scrap",
];

const GENERAL_BOT_PATTERNS: &[&str] = &[
    "googlebot",
    "google-inspectiontool",
    "bingbot",
    "yandexbot",
    "baiduspider",
    "duckduckbot",
    "petalbot",
    "semrushbot",
    "ahrefsbot",
    "mj12bot",
    "dotbot",
    "dataforseobot",
    "seznambot",
    "headlesschrome",
    "lightpanda",
    "phantomjs",
    "puppeteer",
    "playwright",
    "selenium",
    "python-requests",
    "python-urllib",
    "curl/",
    "wget/",
    "go-http-client",
    "okhttp",
    "libwww-perl",
    "scrapy",
    "axios/",
    "node-fetch",
    "uptimerobot",
    "pingdom",
    "statuscake",
];

const GENERIC_BOT_TOKENS: &[&str] = &["bot", "crawler", "spider", "scraper", "fetcher"];

/// 流量来源细分分类，用于归因守门、分析打标与防误计转化。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceTrafficClass {
    #[default]
    Human,
    AdCrawler,
    Preview,
    Prefetch,
    Bot,
}

impl DeviceTrafficClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::AdCrawler => "ad_crawler",
            Self::Preview => "preview",
            Self::Prefetch => "prefetch",
            Self::Bot => "bot",
        }
    }

    pub const fn is_human(self) -> bool {
        matches!(self, Self::Human)
    }

    pub const fn is_automated(self) -> bool {
        !self.is_human()
    }
}

/// 结合 User-Agent 与 HTTP 头中的 `Sec-Purpose` / `Purpose` / `X-Purpose` 判定流量细分。
pub fn classify_traffic(user_agent: &str, headers: Option<&HeaderMap>) -> DeviceTrafficClass {
    let sec_purpose = headers
        .and_then(|h| h.get("sec-purpose"))
        .and_then(|v| v.to_str().ok());
    let purpose = headers
        .and_then(|h| h.get("purpose").or_else(|| h.get("x-purpose")))
        .and_then(|v| v.to_str().ok());
    classify_traffic_headers(user_agent, purpose, sec_purpose)
}

/// 结合 User-Agent 与显式提取的预取头值判定流量细分。
pub fn classify_traffic_headers(
    user_agent: &str,
    purpose_header: Option<&str>,
    sec_purpose_header: Option<&str>,
) -> DeviceTrafficClass {
    for raw in [purpose_header, sec_purpose_header].into_iter().flatten() {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("prefetch") || lower.contains("prerender") || lower == "preview" {
            return DeviceTrafficClass::Prefetch;
        }
    }

    let ua = user_agent.trim().to_ascii_lowercase();
    if ua.is_empty() {
        return DeviceTrafficClass::Human;
    }
    if AD_CRAWLER_PATTERNS.iter().any(|pat| ua.contains(pat)) {
        return DeviceTrafficClass::AdCrawler;
    }
    if PREVIEW_BOT_PATTERNS.iter().any(|pat| ua.contains(pat)) || contains_word(&ua, "preview") {
        return DeviceTrafficClass::Preview;
    }
    if GENERAL_BOT_PATTERNS.iter().any(|pat| ua.contains(pat))
        || GENERIC_BOT_TOKENS
            .iter()
            .any(|word| contains_word(&ua, word))
    {
        return DeviceTrafficClass::Bot;
    }
    DeviceTrafficClass::Human
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(offset) = haystack[start..].find(needle) {
        let pos = start + offset;
        let end = pos + needle.len();
        let left_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use kxed_core::http::HeaderValue;

    use super::*;

    #[test]
    fn classifies_prefetch_ad_crawler_preview_bot_and_human() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "sec-purpose",
            HeaderValue::from_static("prefetch;prerender"),
        );
        assert_eq!(
            classify_traffic("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0)", Some(&headers)),
            DeviceTrafficClass::Prefetch
        );

        assert_eq!(
            classify_traffic(
                "AdsBot-Google-Mobile (+http://www.google.com/mobile/adsbot.html)",
                None
            ),
            DeviceTrafficClass::AdCrawler
        );
        assert_eq!(
            classify_traffic("meta-externalads/1.1", None),
            DeviceTrafficClass::AdCrawler
        );
        assert_eq!(
            classify_traffic("WhatsApp/2.23.20.0 A", None),
            DeviceTrafficClass::Preview
        );
        assert_eq!(
            classify_traffic("TelegramBot (like TwitterBot)", None),
            DeviceTrafficClass::Preview
        );
        assert_eq!(
            classify_traffic("curl/8.7.1", None),
            DeviceTrafficClass::Bot
        );
        assert_eq!(
            classify_traffic(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 Chrome/125.0",
                None
            ),
            DeviceTrafficClass::Human
        );
    }
}
