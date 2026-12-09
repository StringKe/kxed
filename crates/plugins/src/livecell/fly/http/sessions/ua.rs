//! 从 `User-Agent` 字符串轻量解析可读的浏览器与操作系统摘要；原始文本仅作受转义展示，不参与任何安全判断。

/// 将原始 `User-Agent` 解析为简洁摘要（如 `Chrome · macOS`、`Safari · iPhone`）；无法识别时返回 `None`。
pub(super) fn parse_user_agent(raw: Option<&str>) -> Option<String> {
    let ua = raw?.trim();
    if ua.is_empty() {
        return None;
    }
    let browser = detect_browser(ua);
    let os = detect_os(ua);
    match (browser, os) {
        (Some(browser), Some(os)) => Some(format!("{browser} · {os}")),
        (Some(browser), None) => Some(browser.to_owned()),
        (None, Some(os)) => Some(os.to_owned()),
        (None, None) => None,
    }
}

fn detect_browser(ua: &str) -> Option<&'static str> {
    if ua.contains("Edg/") || ua.contains("EdgA/") || ua.contains("EdgiOS/") || ua.contains("Edge/")
    {
        Some("Edge")
    } else if ua.contains("OPR/") || ua.contains("Opera") {
        Some("Opera")
    } else if ua.contains("Firefox/") || ua.contains("FxiOS/") {
        Some("Firefox")
    } else if ua.contains("CriOS/") || ua.contains("Chrome/") || ua.contains("Chromium/") {
        Some("Chrome")
    } else if ua.contains("Safari/") {
        Some("Safari")
    } else if ua.contains("curl/") {
        Some("curl")
    } else {
        None
    }
}

fn detect_os(ua: &str) -> Option<&'static str> {
    if ua.contains("iPhone") {
        Some("iPhone")
    } else if ua.contains("iPad") {
        Some("iPad")
    } else if ua.contains("Android") {
        Some("Android")
    } else if ua.contains("Windows") {
        Some("Windows")
    } else if ua.contains("Macintosh") || ua.contains("Mac OS X") {
        Some("macOS")
    } else if ua.contains("Linux") {
        Some("Linux")
    } else {
        None
    }
}

/// 对无法识别的原始 `User-Agent` 做安全单行截断摘要（超过 `max_chars` 时以 `…` 结尾）；纯空白返回 `None`。
pub(super) fn truncate_user_agent(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let ua = raw?.trim();
    if ua.is_empty() || max_chars == 0 {
        return None;
    }
    let normalized: String = ua.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        Some(format!("{head}…"))
    } else {
        Some(head)
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_user_agent, truncate_user_agent};

    #[test]
    fn parses_common_desktop_and_mobile_user_agents() {
        let chrome_mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
        assert_eq!(
            parse_user_agent(Some(chrome_mac)).as_deref(),
            Some("Chrome · macOS")
        );

        let safari_mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_6_1) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
        assert_eq!(
            parse_user_agent(Some(safari_mac)).as_deref(),
            Some("Safari · macOS")
        );

        let firefox_mac =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:132.0) Gecko/20100101 Firefox/132.0";
        assert_eq!(
            parse_user_agent(Some(firefox_mac)).as_deref(),
            Some("Firefox · macOS")
        );

        let safari_iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
        assert_eq!(
            parse_user_agent(Some(safari_iphone)).as_deref(),
            Some("Safari · iPhone")
        );

        let safari_ipad = "Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
        assert_eq!(
            parse_user_agent(Some(safari_ipad)).as_deref(),
            Some("Safari · iPad")
        );

        let edge_win = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
        assert_eq!(
            parse_user_agent(Some(edge_win)).as_deref(),
            Some("Edge · Windows")
        );

        let firefox_linux =
            "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0";
        assert_eq!(
            parse_user_agent(Some(firefox_linux)).as_deref(),
            Some("Firefox · Linux")
        );

        let chrome_android = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
        assert_eq!(
            parse_user_agent(Some(chrome_android)).as_deref(),
            Some("Chrome · Android")
        );

        assert_eq!(
            parse_user_agent(Some("curl/8.7.1")).as_deref(),
            Some("curl")
        );
        assert_eq!(parse_user_agent(None), None);
        assert_eq!(parse_user_agent(Some("   ")), None);
        assert_eq!(parse_user_agent(Some("<script>alert(1)</script>")), None);
    }

    #[test]
    fn truncates_unknown_user_agent_safely() {
        assert_eq!(truncate_user_agent(None, 24), None);
        assert_eq!(truncate_user_agent(Some("   "), 24), None);
        assert_eq!(
            truncate_user_agent(Some("CustomClient/1.0"), 24).as_deref(),
            Some("CustomClient/1.0")
        );
        let long = "CustomAgent/9.9.9   (InternalBuild;   VeryLongPlatformIdentifier1234567890)";
        let truncated = truncate_user_agent(Some(long), 24).expect("truncated");
        assert_eq!(truncated, "CustomAgent/9.9.9 (Inter…");
    }
}
