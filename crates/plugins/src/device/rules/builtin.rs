//! 内置高覆盖率默认规则集：Bot、国内外主流 App WebView、OS、浏览器与排版引擎。

use super::{
    compile_static_regex, CompiledAppRule, CompiledBotRule, CompiledBrowserRule, CompiledOsRule,
};

pub(super) fn compile_bots() -> Vec<CompiledBotRule> {
    let defs: &[(&str, &str)] = &[
        (r"(?i)Googlebot", "Googlebot"),
        (r"(?i)Bingbot", "Bingbot"),
        (r"(?i)Baiduspider", "Baiduspider"),
        (r"(?i)Bytespider", "Bytespider"),
        (r"(?i)YandexBot", "YandexBot"),
        (r"(?i)DuckDuckBot", "DuckDuckBot"),
        (r"(?i)Sogou\s*(?:web|inst|Pic|News)?\s*spider", "Sogou"),
        (r"(?i)360Spider", "360Spider"),
        (r"(?i)YisouSpider", "YisouSpider"),
        (r"(?i)PetalBot", "PetalBot"),
        (r"(?i)Applebot", "Applebot"),
        (r"(?i)GPTBot", "GPTBot"),
        (r"(?i)ChatGPT-User", "ChatGPT-User"),
        (r"(?i)OAI-SearchBot", "OAI-SearchBot"),
        (r"(?i)ClaudeBot|Claude-Web|anthropic-ai", "ClaudeBot"),
        (r"(?i)PerplexityBot", "PerplexityBot"),
        (r"(?i)CCBot", "CCBot"),
        (r"(?i)facebookexternalhit", "FacebookExternalHit"),
        (r"(?i)Twitterbot", "Twitterbot"),
        (r"(?i)LinkedInBot", "LinkedInBot"),
        (r"(?i)TelegramBot", "TelegramBot"),
        (r"(?i)Slackbot", "Slackbot"),
        (r"(?i)Discordbot", "Discordbot"),
        (r"(?i)WhatsApp/", "WhatsApp"),
        (r"(?i)AhrefsBot", "AhrefsBot"),
        (r"(?i)SemrushBot", "SemrushBot"),
        (r"(?i)UptimeRobot", "UptimeRobot"),
        (r"(?i)Pingdom", "Pingdom"),
        (r"(?i)HeadlessChrome", "HeadlessChrome"),
        (r"(?i)Chrome-Lighthouse|Lighthouse", "Lighthouse"),
        (r"(?i)Scrapy/", "Scrapy"),
        (r"(?i)^curl/", "curl"),
        (r"(?i)^Wget/", "Wget"),
        (r"(?i)python-requests/", "python-requests"),
        (r"(?i)Go-http-client/", "Go-http-client"),
        (r"(?i)Apache-HttpClient/", "Apache-HttpClient"),
        (r"(?i)^axios/", "axios"),
        (r"(?i)node-fetch/", "node-fetch"),
        (r"(?i)\b([a-z0-9_-]*(?:bot|spider|crawler))\b", "$1"),
    ];
    defs.iter()
        .map(|(pattern, name)| CompiledBotRule {
            regex: compile_static_regex(pattern),
            name: (*name).to_owned(),
        })
        .collect()
}

pub(super) fn compile_apps() -> Vec<CompiledAppRule> {
    let defs: &[(&str, &str)] = &[
        (r"(?i)MicroMessenger/", "WeChat"),
        (r"(?i)AlipayClient/", "Alipay"),
        (
            r"(?i)(?:aweme[_/]|Douyin|BytedanceWebview.*Aweme)",
            "Douyin",
        ),
        (r"(?i)(?:TikTok|musical_ly|Trill/)", "TikTok"),
        (
            r"(?i)(?:xhsdiscover|Xiaohongshu|\bdiscover/\d)",
            "Xiaohongshu",
        ),
        (r"(?i)(?:__weibo__|Weibo)", "Weibo"),
        (r"(?i)DingTalk/", "DingTalk"),
        (r"(?i)(?:Lark/|Feishu/)", "Lark"),
        (r"(?i)(?:^|[^A-Za-z])QQ/\d", "QQ"),
        (r"AliApp\(TB/", "Taobao"),
        (r"AliApp\(TM/", "Tmall"),
        (r"(?i)baiduboxapp/", "Baidu"),
        (r"(?i)NewsArticle/", "Toutiao"),
        (r"(?i)(?:Kwai/|Kuaishou)", "Kuaishou"),
        (r"(?i)BiliApp/", "Bilibili"),
        (r"(?i)ZhihuHybrid", "Zhihu"),
        (r"(?i)Meituan", "Meituan"),
        (r"FBAN/|FBAV/", "Facebook"),
        (r"(?i)\bInstagram\b", "Instagram"),
        (r"(?i)\bLine/\d", "Line"),
        (r"(?i)LinkedInApp", "LinkedIn"),
        (r"(?i)Snapchat", "Snapchat"),
    ];
    defs.iter()
        .map(|(pattern, name)| CompiledAppRule {
            regex: compile_static_regex(pattern),
            name: (*name).to_owned(),
        })
        .collect()
}

pub(super) fn compile_oss() -> Vec<CompiledOsRule> {
    let defs: &[(&str, &str, Option<&str>)] = &[
        (
            r"(?i)HarmonyOS(?:\s+|/)?(\d+(?:[._]\d+)*)",
            "HarmonyOS",
            Some("$1"),
        ),
        (
            r"(?i)OpenHarmony(?:\s+|/)?(\d+(?:[._]\d+)*)",
            "HarmonyOS",
            Some("$1"),
        ),
        (r"(?i)HarmonyOS|OpenHarmony", "HarmonyOS", None),
        (r"iPad.*CPU(?: OS)? (\d+(?:[._]\d+)*)", "iPadOS", Some("$1")),
        (r"iPad", "iPadOS", None),
        (r"(?:iPhone|iPod).*OS (\d+(?:[._]\d+)*)", "iOS", Some("$1")),
        (r"iPhone|iPod", "iOS", None),
        (r"Android(?:\s+|/)(\d+(?:[._]\d+)*)", "Android", Some("$1")),
        (r"Android", "Android", None),
        (r"Windows NT 10\.0", "Windows", Some("10")),
        (r"Windows NT 6\.3", "Windows", Some("8.1")),
        (r"Windows NT 6\.2", "Windows", Some("8")),
        (r"Windows NT 6\.1", "Windows", Some("7")),
        (r"Windows NT (\d+(?:\.\d+)?)", "Windows", Some("$1")),
        (r"Windows", "Windows", None),
        (r"Mac OS X (\d+(?:[._]\d+)*)", "macOS", Some("$1")),
        (r"Macintosh", "macOS", None),
        (r"CrOS [^ ]+ (\d+(?:\.\d+)*)", "ChromeOS", Some("$1")),
        (r"CrOS", "ChromeOS", None),
        (r"Linux", "Linux", None),
    ];
    defs.iter()
        .map(|(pattern, name, version)| CompiledOsRule {
            regex: compile_static_regex(pattern),
            name: (*name).to_owned(),
            version: version.map(str::to_owned),
        })
        .collect()
}

type BrowserRuleDef = (
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
);

pub(super) fn compile_browsers() -> Vec<CompiledBrowserRule> {
    let defs: &[BrowserRuleDef] = &[
        (r"EdgA?/(\d+(?:\.\d+)*)", "Edge", Some("$1"), Some("Blink")),
        (
            r"EdgiOS/(\d+(?:\.\d+)*)",
            "Edge",
            Some("$1"),
            Some("WebKit"),
        ),
        (r"OPR/(\d+(?:\.\d+)*)", "Opera", Some("$1"), Some("Blink")),
        (
            r"OPiOS/(\d+(?:\.\d+)*)",
            "Opera",
            Some("$1"),
            Some("WebKit"),
        ),
        (
            r"SamsungBrowser/(\d+(?:\.\d+)*)",
            "Samsung Internet",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"UCBrowser/(\d+(?:\.\d+)*)",
            "UC Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"MQQBrowser/(\d+(?:\.\d+)*)",
            "QQ Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (r"Quark/(\d+(?:\.\d+)*)", "Quark", Some("$1"), Some("Blink")),
        (
            r"HuaweiBrowser/(\d+(?:\.\d+)*)",
            "Huawei Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"MiuiBrowser/(\d+(?:\.\d+)*)",
            "Miui Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"HeyTapBrowser/(\d+(?:\.\d+)*)",
            "HeyTap Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"VivoBrowser/(\d+(?:\.\d+)*)",
            "Vivo Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"baidubrowser/(\d+(?:\.\d+)*)",
            "Baidu Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"Vivaldi/(\d+(?:\.\d+)*)",
            "Vivaldi",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"YaBrowser/(\d+(?:\.\d+)*)",
            "Yandex Browser",
            Some("$1"),
            Some("Blink"),
        ),
        (r"Brave/(\d+(?:\.\d+)*)", "Brave", Some("$1"), Some("Blink")),
        (
            r"Firefox/(\d+(?:\.\d+)*)",
            "Firefox",
            Some("$1"),
            Some("Gecko"),
        ),
        (
            r"FxiOS/(\d+(?:\.\d+)*)",
            "Firefox",
            Some("$1"),
            Some("WebKit"),
        ),
        (
            r"Chrome/(\d+(?:\.\d+)*)",
            "Chrome",
            Some("$1"),
            Some("Blink"),
        ),
        (
            r"CriOS/(\d+(?:\.\d+)*)",
            "Chrome",
            Some("$1"),
            Some("WebKit"),
        ),
        (
            r"Version/(\d+(?:\.\d+)*).*Safari/",
            "Safari",
            Some("$1"),
            Some("WebKit"),
        ),
        (
            r"Safari/(\d+(?:\.\d+)*)",
            "Safari",
            Some("$1"),
            Some("WebKit"),
        ),
        (
            r"MSIE (\d+(?:\.\d+)*)",
            "Internet Explorer",
            Some("$1"),
            Some("Trident"),
        ),
        (
            r"Trident/.*rv:(\d+(?:\.\d+)*)",
            "Internet Explorer",
            Some("$1"),
            Some("Trident"),
        ),
    ];
    defs.iter()
        .map(|(pattern, name, version, engine)| CompiledBrowserRule {
            regex: compile_static_regex(pattern),
            name: (*name).to_owned(),
            version: version.map(str::to_owned),
            engine: engine.map(str::to_owned),
        })
        .collect()
}
