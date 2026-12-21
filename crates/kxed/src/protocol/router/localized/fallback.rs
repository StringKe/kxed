//! 无 `i18n` 特性时的轻量 BCP 47 规范化与 `Accept-Language` 回退解析。

const MAX_LOCALE_BYTES: usize = 64;
const MAX_ACCEPT_LANGUAGE_BYTES: usize = 1024;

pub(super) fn negotiate_without_i18n(
    cookie: Option<&str>,
    accept_language: Option<&str>,
    supported: &[String],
    default: &str,
) -> String {
    if let Some(tag) = cookie.and_then(canonicalize_bcp47_tag) {
        if let Some(matched) = match_locale(&tag, supported) {
            return matched.to_owned();
        }
    }
    let Some(header) = accept_language.filter(|header| header.len() <= MAX_ACCEPT_LANGUAGE_BYTES)
    else {
        return default.to_owned();
    };
    for requested in parse_accept_language(header) {
        if let Some(matched) = match_locale(&requested, supported) {
            return matched.to_owned();
        }
    }
    default.to_owned()
}

pub(super) fn canonicalize_bcp47_tag(tag: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty()
        || tag.len() > MAX_LOCALE_BYTES
        || !tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if !((2..=3).contains(&language.len()) || (5..=8).contains(&language.len()))
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    let mut canonical = vec![language.to_ascii_lowercase()];
    let mut has_script = false;
    let mut has_region = false;
    let mut in_variants = false;
    for subtag in parts {
        if subtag.is_empty() {
            return None;
        }
        let len = subtag.len();
        let all_alpha = subtag.bytes().all(|byte| byte.is_ascii_alphabetic());
        let all_digit = subtag.bytes().all(|byte| byte.is_ascii_digit());
        if !has_script && !has_region && !in_variants && len == 4 && all_alpha {
            let mut chars = subtag.chars();
            let first = chars.next()?.to_ascii_uppercase();
            let rest: String = chars.map(|ch| ch.to_ascii_lowercase()).collect();
            canonical.push(format!("{first}{rest}"));
            has_script = true;
        } else if !has_region
            && !in_variants
            && ((len == 2 && all_alpha) || (len == 3 && all_digit))
        {
            canonical.push(subtag.to_ascii_uppercase());
            has_region = true;
        } else if (5..=8).contains(&len) || (len == 4 && subtag.as_bytes()[0].is_ascii_digit()) {
            canonical.push(subtag.to_ascii_lowercase());
            in_variants = true;
        } else {
            return None;
        }
    }
    Some(canonical.join("-"))
}

fn parse_accept_language(header: &str) -> Vec<String> {
    let mut ranges: Vec<(f32, String)> = header
        .split(',')
        .filter_map(|range| {
            let mut parts = range.split(';');
            let tag = canonicalize_bcp47_tag(parts.next()?)?;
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

fn match_locale<'a>(requested: &str, supported: &'a [String]) -> Option<&'a str> {
    let mut current = requested;
    loop {
        if let Some(found) = supported
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(current))
        {
            return Some(found.as_str());
        }
        match current.rfind('-') {
            Some(index) => current = &current[..index],
            None => break,
        }
    }
    let primary = requested.split('-').next()?;
    supported
        .iter()
        .find(|candidate| {
            candidate
                .split('-')
                .next()
                .is_some_and(|language| language.eq_ignore_ascii_case(primary))
        })
        .map(String::as_str)
}
