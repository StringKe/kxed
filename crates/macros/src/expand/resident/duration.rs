//! 将 `idle = "10m"`、`tick = "5s"` 等属性字符串解析为 `Duration` 字面量 token。

use quote::quote;
use std::time::Duration;
use syn::LitStr;

/// 由 `kxed_duration` 解析时长文本（纯 `"0"` 单独映射为 `Duration::ZERO`），展开为标准库 `Duration` 构造字面量，调用方无需直接依赖 `kxed_duration`。
pub(crate) fn parse(argument: &str, literal: &LitStr) -> syn::Result<proc_macro2::TokenStream> {
    let raw = literal.value();
    let trimmed = raw.trim();
    if trimmed == "0" {
        return Ok(quote! { ::std::time::Duration::ZERO });
    }
    let duration =
        kxed_duration::parse_duration(trimmed).map_err(|_| invalid(argument, literal, &raw))?;
    literal_tokens(duration).ok_or_else(|| invalid(argument, literal, &raw))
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

fn invalid(argument: &str, literal: &LitStr, raw: &str) -> syn::Error {
    syn::Error::new_spanned(
        literal,
        format!(
            "invalid #[resident] {argument} duration {raw:?}; use a count plus a unit such as ns/us/ms/s/m/h/d, or \"0\""
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_known_units_and_zero() {
        for (input, expected) in [
            ("0", "Duration :: ZERO"),
            ("10m", "Duration :: from_millis (600000u64)"),
            ("500ms", "Duration :: from_millis (500u64)"),
            ("2h", "Duration :: from_millis (7200000u64)"),
            ("1d", "Duration :: from_millis (86400000u64)"),
            ("250us", "Duration :: from_micros (250u64)"),
            ("7ns", "Duration :: from_nanos (7u64)"),
        ] {
            let literal = LitStr::new(input, proc_macro2::Span::call_site());
            let tokens = parse("idle", &literal).unwrap_or_else(|error| panic!("{input}: {error}"));
            assert!(
                tokens.to_string().ends_with(expected),
                "{input} -> {tokens}"
            );
        }
    }

    #[test]
    fn rejects_unknown_unit_and_garbage() {
        for input in ["10x", "abc", "", "-5s", "5"] {
            let literal = LitStr::new(input, proc_macro2::Span::call_site());
            assert!(
                parse("tick", &literal).is_err(),
                "{input} should be rejected"
            );
        }
    }
}
