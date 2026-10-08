use super::{Class, Outcome, ATTR};
use crate::support::set_once;
use proc_macro2::Span;
use syn::{Ident, LitStr, Member, Variant};

pub(super) fn parse_variant(variant: &Variant) -> syn::Result<Outcome> {
    let mut attrs = variant
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident(ATTR));
    let Some(attr) = attrs.next() else {
        return Err(syn::Error::new_spanned(
            &variant.ident,
            "every variant needs #[call_failure(code = \"..\")] or #[call_failure(transparent)]",
        ));
    };
    if let Some(extra) = attrs.next() {
        return Err(syn::Error::new_spanned(
            extra,
            "duplicate #[call_failure] attribute; merge the arguments into one",
        ));
    }
    let mut code: Option<LitStr> = None;
    let mut class: Option<Class> = None;
    let mut executed: Option<(bool, Span)> = None;
    let mut transparent = None;
    let mut from = None;
    attr.parse_nested_meta(|meta| {
        if meta.path.is_ident("code") {
            let value: LitStr = meta.value()?.parse()?;
            check_code(&value)?;
            set_once(ATTR, &mut code, value, &meta)
        } else if meta.path.is_ident("class") {
            let value: Ident = meta.value()?.parse()?;
            let parsed = parse_class(&value)?;
            set_once(ATTR, &mut class, parsed, &meta)
        } else if meta.path.is_ident("executed") {
            let value: syn::LitBool = meta.value()?.parse()?;
            set_once(ATTR, &mut executed, (value.value, value.span), &meta)
        } else if meta.path.is_ident("transparent") {
            set_once(ATTR, &mut transparent, meta.path.clone(), &meta)
        } else if meta.path.is_ident("from") {
            set_once(ATTR, &mut from, meta.path.clone(), &meta)
        } else {
            Err(meta.error(
                "unsupported #[call_failure] argument; expected code, class, executed, transparent or from",
            ))
        }
    })?;
    if let Some(path) = transparent {
        if code.is_some() || class.is_some() || executed.is_some() {
            return Err(syn::Error::new_spanned(
                path,
                "#[call_failure(transparent)] takes code, class and executed from the field; remove them",
            ));
        }
        return transparent_outcome(variant, from.is_some());
    }
    if let Some(path) = from {
        return Err(syn::Error::new_spanned(
            path,
            "`from` needs #[call_failure(transparent)] on a single-field variant",
        ));
    }
    let Some(code) = code else {
        return Err(syn::Error::new_spanned(
            attr,
            "#[call_failure] needs code = \"..\" unless the variant is transparent",
        ));
    };
    let class = class.unwrap_or(Class::Settled);
    let executed = match (class, executed) {
        (Class::Settled, Some((value, _))) => value,
        (_, Some((_, span))) => {
            return Err(syn::Error::new(
                span,
                "executed applies to class = settled only; not_executed never ran and indeterminate may have run",
            ));
        }
        (class, None) => class != Class::NotExecuted,
    };
    Ok(Outcome::Declared {
        code,
        class,
        executed,
    })
}

fn transparent_outcome(variant: &Variant, from: bool) -> syn::Result<Outcome> {
    let mut fields = variant.fields.iter();
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return Err(syn::Error::new_spanned(
            &variant.ident,
            "#[call_failure(transparent)] needs exactly one field that implements CallFailure",
        ));
    };
    let member = match &field.ident {
        Some(ident) => Member::Named(ident.clone()),
        None => Member::Unnamed(0.into()),
    };
    Ok(Outcome::Transparent {
        member,
        ty: Box::new(field.ty.clone()),
        from,
    })
}

fn parse_class(value: &Ident) -> syn::Result<Class> {
    match value.to_string().as_str() {
        "not_executed" => Ok(Class::NotExecuted),
        "indeterminate" => Ok(Class::Indeterminate),
        "settled" => Ok(Class::Settled),
        _ => Err(syn::Error::new_spanned(
            value,
            "class must be not_executed, indeterminate or settled",
        )),
    }
}

/// 与 `AppErr::with_code` 的运行期断言同一条规则，提前到编译期。
fn check_code(value: &LitStr) -> syn::Result<()> {
    let code = value.value();
    let valid = !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    if valid {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            value,
            "call_failure code must be non-empty [a-z0-9_]",
        ))
    }
}
