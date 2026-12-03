use crate::Locale;

/// 用户显式选择语言时写入的 cookie 名，HTTP 与 Livecell 共用，同一浏览器的选择在两边一致。
pub const LOCALE_COOKIE: &str = "kxed_locale";

/// 一年：语言是长期偏好，不随会话结束。
pub const LOCALE_COOKIE_MAX_AGE: u64 = 365 * 24 * 60 * 60;

/// 一条 `Cookie` 请求头里 `kxed_locale` 的值；同名出现多次时取第一个。
pub fn cookie_locale(header: &str) -> Option<&str> {
    cookie_locale_named(header, LOCALE_COOKIE)
}

/// 一条 `Cookie` 请求头里指定名称 cookie 的值；同名出现多次时取第一个。
pub fn cookie_locale_named<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(cookie_name, value)| (cookie_name == name).then_some(value))
}

/// 写入用户选择的 `Set-Cookie` 值。`HttpOnly` 让页面脚本读不到，切换只经服务端入口；`secure` 由宿主按是否走 HTTPS 决定。
pub fn locale_set_cookie(locale: &Locale, secure: bool) -> String {
    locale_set_cookie_named(LOCALE_COOKIE, locale.as_str(), secure)
}

/// 使用指定 cookie 名写入用户语言选择的 `Set-Cookie` 值。
pub fn locale_set_cookie_named(name: &str, locale: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{name}={locale}; Path=/; Max-Age={LOCALE_COOKIE_MAX_AGE}; HttpOnly; SameSite=Lax{secure}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_locale_cookie_reads_and_writes_custom_name_without_breaking_default() {
        let header = "kxed_locale=en; acme_locale=zh-CN; acme_locale=ar";
        assert_eq!(cookie_locale(header), Some("en"));
        assert_eq!(cookie_locale_named(header, "acme_locale"), Some("zh-CN"));
        assert_eq!(cookie_locale_named(header, "other_locale"), None);

        assert_eq!(
            locale_set_cookie_named("acme_locale", "zh-CN", true),
            "acme_locale=zh-CN; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax; Secure"
        );
        assert_eq!(
            locale_set_cookie_named("acme_locale", "en", false),
            "acme_locale=en; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax"
        );
    }
}
