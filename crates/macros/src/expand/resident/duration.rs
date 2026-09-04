//! `idle = "10m"` / `tick = "5s"` 这类属性字符串到 `Duration` 字面量 token
//! 的解析。

use quote::quote;
use syn::LitStr;

/// 支持的单位：`ns`、`us`、`ms`、`s`、`m`、`h`、`d`；纯 `"0"` 视为
/// `Duration::ZERO`。返回的 token 是 `Duration::from_millis`/`ZERO` 字面量，
/// 由 consumer 在自己的 crate 里编译，不依赖任何外部 duration 解析库。
pub(crate) fn parse(argument: &str, literal: &LitStr) -> syn::Result<proc_macro2::TokenStream> {
    let raw = literal.value();
    let trimmed = raw.trim();
    if trimmed == "0" {
        return Ok(quote! { ::std::time::Duration::ZERO });
    }
    let split_at = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| invalid(argument, literal, &raw))?;
    let (digits, unit) = trimmed.split_at(split_at);
    let count: u64 = digits
        .parse()
        .map_err(|_| invalid(argument, literal, &raw))?;
    let millis = match unit {
        "ns" => return Ok(quote! { ::std::time::Duration::from_nanos(#count) }),
        "us" => return Ok(quote! { ::std::time::Duration::from_micros(#count) }),
        "ms" => Some(count),
        "s" => count.checked_mul(1_000),
        "m" => count.checked_mul(60_000),
        "h" => count.checked_mul(3_600_000),
        "d" => count.checked_mul(86_400_000),
        _ => return Err(invalid(argument, literal, &raw)),
    }
    .ok_or_else(|| invalid(argument, literal, &raw))?;
    Ok(quote! { ::std::time::Duration::from_millis(#millis) })
}

fn invalid(argument: &str, literal: &LitStr, raw: &str) -> syn::Error {
    syn::Error::new_spanned(
        literal,
        format!(
            "invalid #[resident] {argument} duration {raw:?}; use a count plus ns/us/ms/s/m/h/d, or \"0\""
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
        for input in ["10x", "abc", "", "-5s"] {
            let literal = LitStr::new(input, proc_macro2::Span::call_site());
            assert!(
                parse("tick", &literal).is_err(),
                "{input} should be rejected"
            );
        }
    }
}
