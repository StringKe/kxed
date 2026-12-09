//! 宏展开期共享的 `kxed_duration` 解析与 `Duration` 字面量构造助手。

use quote::quote;
use std::ops::RangeInclusive;
use std::time::Duration;

/// 解析整毫秒时长并校验范围；`allow_zero` 为 `true` 时额外放行 `0ms`。
pub(crate) fn parse_whole_millis_in(
    text: &str,
    range: RangeInclusive<u64>,
    allow_zero: bool,
) -> Option<u64> {
    let duration = kxed_duration::parse_duration(text.trim()).ok()?;
    if duration.subsec_nanos() % 1_000_000 != 0 {
        return None;
    }
    let millis = u64::try_from(duration.as_millis()).ok()?;
    if (allow_zero && millis == 0) || range.contains(&millis) {
        Some(millis)
    } else {
        None
    }
}

/// 解析正整秒时长（`subsec_nanos == 0` 且 `as_secs > 0`）。
pub(crate) fn parse_whole_secs_nonzero(text: &str) -> Option<u64> {
    kxed_duration::parse_duration(text.trim())
        .ok()
        .filter(|duration| duration.subsec_nanos() == 0 && duration.as_secs() > 0)
        .map(|duration| duration.as_secs())
}

/// 解析时长文本（纯 `"0"` 单独映射为 `Duration::ZERO`），展开为标准库 `Duration` 构造字面量。
pub(crate) fn parse_duration_tokens(text: &str) -> Option<proc_macro2::TokenStream> {
    let trimmed = text.trim();
    if trimmed == "0" {
        return Some(quote! { ::std::time::Duration::ZERO });
    }
    let duration = kxed_duration::parse_duration(trimmed).ok()?;
    literal_tokens(duration)
}

/// 优先选择粒度最粗的整除构造器以保持展开代码可读；超出 `u64` 范围时返回 `None`。
fn literal_tokens(duration: Duration) -> Option<proc_macro2::TokenStream> {
    let nanos = duration.as_nanos();
    if nanos == 0 {
        return Some(quote! { ::std::time::Duration::ZERO });
    }
    if nanos.is_multiple_of(1_000_000) {
        let millis = u64::try_from(nanos / 1_000_000).ok()?;
        return Some(quote! { ::std::time::Duration::from_millis(#millis) });
    }
    if nanos.is_multiple_of(1_000) {
        let micros = u64::try_from(nanos / 1_000).ok()?;
        return Some(quote! { ::std::time::Duration::from_micros(#micros) });
    }
    let nanos = u64::try_from(nanos).ok()?;
    Some(quote! { ::std::time::Duration::from_nanos(#nanos) })
}
