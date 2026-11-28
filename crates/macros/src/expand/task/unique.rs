use super::args::Exclusive;
use super::key_method;
use quote::quote;
use syn::LitStr;

const PERIOD_FORM: &str = "task unique_period must be whole milliseconds within 1ms..=365d; write unique_period = \"10m\"";
const MAX_PERIOD_MS: u64 = 365 * 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum UniqueUntil {
    Started,
    Finished,
}

impl UniqueUntil {
    pub(super) fn variant(self) -> &'static str {
        match self {
            Self::Started => "UntilStarted",
            Self::Finished => "UntilFinished",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum UniqueOnConflict {
    Keep,
    Replace,
}

impl UniqueOnConflict {
    pub(super) fn variant(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Replace => "Replace",
        }
    }
}

/// `#[task]` 里与唯一键相关的声明参数。
pub(super) struct Declared<'a> {
    pub key: Option<&'a Exclusive>,
    pub until: Option<UniqueUntil>,
    pub period_ms: Option<u64>,
    pub conflict: Option<UniqueOnConflict>,
    pub fields_in: Option<&'a syn::Ident>,
}

/// 展开成 `TaskSpec` 的唯一键常量与 `unique_key` 方法，没写的参数不生成，沿用 trait 缺省。
pub(super) fn declarations(
    declared: &Declared<'_>,
    private: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let key = declared.key.map(|template| {
        let method = key_method(template, quote!(unique_key), declared.fields_in);
        quote!(const UNIQUE: bool = true; #method)
    });
    let policy = declared.until.map(|until| {
        let variant = syn::Ident::new(until.variant(), proc_macro2::Span::call_site());
        quote!(const UNIQUE_POLICY: #private::UniquePolicy = #private::UniquePolicy::#variant;)
    });
    let period = declared.period_ms.map(|millis| {
        quote!(const UNIQUE_PERIOD: ::core::option::Option<::core::time::Duration> = ::core::option::Option::Some(::core::time::Duration::from_millis(#millis));)
    });
    let conflict = declared.conflict.map(|conflict| {
        let variant = syn::Ident::new(conflict.variant(), proc_macro2::Span::call_site());
        quote!(const UNIQUE_CONFLICT: #private::UniqueConflict = #private::UniqueConflict::#variant;)
    });
    quote!(#key #policy #period #conflict)
}

/// 只给两档；缺省 `finished` 挡到同键的那一条结束，`started` 只挡到它开始执行。
pub(super) fn parse_unique_until(value: LitStr) -> syn::Result<UniqueUntil> {
    match value.value().as_str() {
        "started" => Ok(UniqueUntil::Started),
        "finished" => Ok(UniqueUntil::Finished),
        _ => Err(syn::Error::new_spanned(
            value,
            "task unique_until must be started or finished; write unique_until = \"started\"",
        )),
    }
}

/// 缺省 `keep` 返回已有那一条；`replace` 在它还没开始执行时取消它，让新提交入队。
pub(super) fn parse_unique_on_conflict(value: LitStr) -> syn::Result<UniqueOnConflict> {
    match value.value().as_str() {
        "keep" => Ok(UniqueOnConflict::Keep),
        "replace" => Ok(UniqueOnConflict::Replace),
        _ => Err(syn::Error::new_spanned(
            value,
            "task unique_on_conflict must be keep or replace; write unique_on_conflict = \"replace\"",
        )),
    }
}

/// 与 `Unique::with_period` 同一范围；展开成毫秒常量。
pub(super) fn parse_unique_period(value: LitStr) -> syn::Result<u64> {
    let invalid = || syn::Error::new_spanned(&value, PERIOD_FORM);
    let duration = kxed_duration::parse_duration(value.value().trim()).map_err(|_| invalid())?;
    let millis = u64::try_from(duration.as_millis()).map_err(|_| invalid())?;
    if duration.subsec_nanos() % 1_000_000 == 0 && (1..=MAX_PERIOD_MS).contains(&millis) {
        Ok(millis)
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(text: &str) -> LitStr {
        syn::parse_str(&format!("{text:?}")).unwrap()
    }

    #[test]
    fn periods_are_whole_milliseconds_up_to_a_year() {
        let period = |text: &str| parse_unique_period(literal(text));
        assert_eq!(period("10m").unwrap(), 600_000);
        assert_eq!(period("1ms").unwrap(), 1);
        assert_eq!(period("365d").unwrap(), MAX_PERIOD_MS);
        for invalid in ["", "10", "0s", "1500us", "366d", "soon"] {
            let error = period(invalid).unwrap_err().to_string();
            assert!(
                error.contains("unique_period = \"10m\""),
                "{invalid}: {error}"
            );
        }
    }

    #[test]
    fn on_conflict_takes_keep_or_replace() {
        let conflict = |text: &str| parse_unique_on_conflict(literal(text));
        assert_eq!(conflict("keep").unwrap(), UniqueOnConflict::Keep);
        assert_eq!(conflict("replace").unwrap(), UniqueOnConflict::Replace);
        let error = conflict("drop").unwrap_err().to_string();
        assert!(
            error.contains("unique_on_conflict = \"replace\""),
            "{error}"
        );
    }
}
