use crate::locale::language_id;
use crate::{Locale, MAX_LOCALE_BYTES};
use fluent_langneg::{negotiate_languages, NegotiationStrategy};
use unic_langid::LanguageIdentifier;

/// `Accept-Language` 超出这个长度就整条不用：浏览器真实发送的远小于它，超长只可能是构造的。
pub const MAX_ACCEPT_LANGUAGE_BYTES: usize = 1024;

/// 协商输入，按优先级排列：路径语言前缀、显式选择的 cookie、账户偏好、浏览器 `Accept-Language`。
#[derive(Clone, Copy, Debug, Default)]
pub struct LocaleInputs<'a> {
    pub path: Option<&'a str>,
    pub cookie: Option<&'a str>,
    pub viewer: Option<&'a str>,
    pub accept_language: Option<&'a str>,
}

/// 每个来源独立判定，解析失败或不在 `supported` 里就落到下一个来源，最后是 `default`。
pub fn negotiate(inputs: LocaleInputs<'_>, supported: &[Locale], default: &Locale) -> Locale {
    let available: Vec<LanguageIdentifier> = supported.iter().map(Locale::id).collect();
    let explicit = [inputs.path, inputs.cookie, inputs.viewer]
        .into_iter()
        .flatten()
        .filter(|tag| tag.len() <= MAX_LOCALE_BYTES)
        .filter_map(language_id);
    for requested in explicit {
        if let Some(found) = best(&[requested], &available) {
            return found;
        }
    }
    if let Some(header) = inputs
        .accept_language
        .filter(|header| header.len() <= MAX_ACCEPT_LANGUAGE_BYTES)
    {
        if let Some(found) = best(&accepted(header), &available) {
            return found;
        }
    }
    default.clone()
}

/// 按 q 值从高到低排列的语言范围，同权重保持请求头里的顺序；`q=0` 表示不接受，q 值写错的条目整条不用。
/// `fluent_langneg::accepted_languages::parse` 只按出现顺序、忽略权重，所以在这里排序。
fn accepted(header: &str) -> Vec<LanguageIdentifier> {
    let mut ranges: Vec<(f32, LanguageIdentifier)> = header
        .split(',')
        .filter_map(|range| {
            let mut parts = range.split(';');
            let tag = language_id(parts.next()?)?;
            let weight = match parts.find_map(|part| {
                let part = part.trim();
                part.strip_prefix("q=").or_else(|| part.strip_prefix("Q="))
            }) {
                Some(value) => value.trim().parse::<f32>().ok()?,
                None => 1.0,
            };
            (weight > 0.0 && weight <= 1.0).then_some((weight, tag))
        })
        .collect();
    ranges.sort_by(|left, right| right.0.total_cmp(&left.0));
    ranges.into_iter().map(|(_, tag)| tag).collect()
}

fn best(requested: &[LanguageIdentifier], available: &[LanguageIdentifier]) -> Option<Locale> {
    let requested: Vec<fluent_langneg::LanguageIdentifier> = requested
        .iter()
        .filter_map(|id| id.to_string().parse().ok())
        .collect();
    let negotiable: Vec<fluent_langneg::LanguageIdentifier> = available
        .iter()
        .map(|id| {
            id.to_string()
                .parse()
                .expect("a canonical language tag is valid for negotiation")
        })
        .collect();
    let found = negotiate_languages(&requested, &negotiable, None, NegotiationStrategy::Lookup)
        .first()
        .copied()?;
    negotiable
        .iter()
        .position(|id| id == found)
        .map(|index| Locale::from_id(&available[index]))
}
