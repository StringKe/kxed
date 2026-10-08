use crate::{Locale, MAX_LOCALE_BYTES};
use fluent_langneg::{accepted_languages, negotiate_languages, NegotiationStrategy};
use unic_langid::LanguageIdentifier;

/// 用户显式选择语言时写入的 cookie 名，与 Livecell 的语言切换共用同一个名字。
pub const LOCALE_COOKIE: &str = "kxed_locale";

/// `Accept-Language` 超出这个长度就整条不用：浏览器真实发送的远小于它，超长只可能是构造的。
pub const MAX_ACCEPT_LANGUAGE_BYTES: usize = 1024;

/// 协商输入，按优先级排列：显式选择的 cookie、账户偏好、浏览器 `Accept-Language`。
#[derive(Clone, Copy, Debug, Default)]
pub struct LocaleInputs<'a> {
    pub cookie: Option<&'a str>,
    pub viewer: Option<&'a str>,
    pub accept_language: Option<&'a str>,
}

/// 每个来源独立判定，解析失败或不在 `supported` 里就落到下一个来源，最后是 `default`。
pub fn negotiate(inputs: LocaleInputs<'_>, supported: &[Locale], default: &Locale) -> Locale {
    let available: Vec<LanguageIdentifier> = supported.iter().map(Locale::id).collect();
    let explicit = [inputs.cookie, inputs.viewer]
        .into_iter()
        .flatten()
        .filter(|tag| tag.len() <= MAX_LOCALE_BYTES)
        .filter_map(|tag| tag.trim().parse::<LanguageIdentifier>().ok());
    for requested in explicit {
        if let Some(found) = best(&[requested], &available) {
            return found;
        }
    }
    if let Some(header) = inputs
        .accept_language
        .filter(|header| header.len() <= MAX_ACCEPT_LANGUAGE_BYTES)
    {
        let requested = accepted_languages::parse(header);
        if let Some(found) = best(&requested, &available) {
            return found;
        }
    }
    default.clone()
}

fn best(requested: &[LanguageIdentifier], available: &[LanguageIdentifier]) -> Option<Locale> {
    negotiate_languages(requested, available, None, NegotiationStrategy::Lookup)
        .first()
        .map(|id| Locale::from_id(id))
}
