use crate::Locale;

/// 用户显式选择语言时写入的 cookie 名，HTTP 与 Livecell 共用，同一浏览器的选择在两边一致。
pub const LOCALE_COOKIE: &str = "kxed_locale";

/// 一年：语言是长期偏好，不随会话结束。
pub const LOCALE_COOKIE_MAX_AGE: u64 = 365 * 24 * 60 * 60;

/// 一条 `Cookie` 请求头里 `kxed_locale` 的值；同名出现多次时取第一个。
pub fn cookie_locale(header: &str) -> Option<&str> {
    header
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| (name == LOCALE_COOKIE).then_some(value))
}

/// 写入用户选择的 `Set-Cookie` 值。`HttpOnly` 让页面脚本读不到，切换只经服务端入口；`secure` 由宿主按是否走 HTTPS 决定。
pub fn locale_set_cookie(locale: &Locale, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{LOCALE_COOKIE}={locale}; Path=/; Max-Age={LOCALE_COOKIE_MAX_AGE}; HttpOnly; SameSite=Lax{secure}"
    )
}
