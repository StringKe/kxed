use super::{Class, Outcome, SideEffectShape, ATTR};
use crate::support::{set_flag_once, set_once};
use proc_macro2::Span;
use syn::{Fields, Ident, LitInt, LitStr, Member, Path, Type, Variant};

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
    let mut status: Option<(u16, Span)> = None;
    let mut message: Option<LitStr> = None;
    let mut transparent = None;
    let mut from = None;
    let mut after_side_effect = None;
    attr.parse_nested_meta(|meta| {
        if meta.path.is_ident("code") {
            let value: LitStr = meta.value()?.parse()?;
            check_code(&value)?;
            set_once(ATTR, &mut code, value, &meta)
        } else if meta.path.is_ident("status") {
            let value: LitInt = meta.value()?.parse()?;
            let parsed = parse_status(&value)?;
            set_once(ATTR, &mut status, (parsed, value.span()), &meta)
        } else if meta.path.is_ident("message") {
            let value: LitStr = meta.value()?.parse()?;
            set_once(ATTR, &mut message, value, &meta)
        } else if meta.path.is_ident("class") {
            let value: Ident = meta.value()?.parse()?;
            let parsed = parse_class(&value)?;
            set_once(ATTR, &mut class, parsed, &meta)
        } else if meta.path.is_ident("executed") {
            let value: syn::LitBool = meta.value()?.parse()?;
            set_once(ATTR, &mut executed, (value.value, value.span), &meta)
        } else if meta.path.is_ident("transparent") {
            set_flag_once(ATTR, &mut transparent, meta.path.clone(), &meta)
        } else if meta.path.is_ident("from") {
            set_flag_once(ATTR, &mut from, meta.path.clone(), &meta)
        } else if meta.path.is_ident("after_side_effect") {
            set_flag_once(ATTR, &mut after_side_effect, meta.path.clone(), &meta)
        } else {
            Err(meta.error(
                "unsupported #[call_failure] argument; expected code, class, executed, status, message, transparent, from or after_side_effect",
            ))
        }
    })?;
    if let Some(path) = transparent {
        let declared = code.is_some() || class.is_some() || executed.is_some();
        if declared || status.is_some() || message.is_some() || after_side_effect.is_some() {
            return Err(syn::Error::new_spanned(
                path,
                "#[call_failure(transparent)] takes code, class, executed, status and message from the field; remove them and after_side_effect",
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
    let after_side_effect = after_side_effect
        .map(|path| side_effect_shape(variant, class, &path))
        .transpose()?;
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
    let explicit_status = status.is_some();
    let status = match (class, status) {
        (Class::NotExecuted, Some((SERVICE_UNAVAILABLE, _)) | None) => Some(SERVICE_UNAVAILABLE),
        (Class::NotExecuted, Some((_, span))) => {
            return Err(syn::Error::new(
                span,
                "class = not_executed always converts to 503 so callers resend it; remove status",
            ));
        }
        (_, Some((SERVICE_UNAVAILABLE, span))) => {
            return Err(syn::Error::new(
                span,
                "503 means certainly not executed; write class = not_executed or pick another status",
            ));
        }
        (_, status) => status.map(|(value, _)| value),
    };
    Ok(Outcome::Declared {
        code,
        class,
        executed,
        status,
        explicit_status,
        message,
        after_side_effect,
    })
}

/// 副作用之后的失败结果未知，只能落在 `indeterminate` 变体；字段只收 `SideEffectFailure`，`?` 才能直接构造它。
fn side_effect_shape(variant: &Variant, class: Class, path: &Path) -> syn::Result<SideEffectShape> {
    if class != Class::Indeterminate {
        return Err(syn::Error::new_spanned(
            path,
            "after_side_effect needs class = indeterminate: a failure after a committed side effect may have run",
        ));
    }
    match &variant.fields {
        Fields::Unit => Ok(SideEffectShape::Unit),
        Fields::Unnamed(fields)
            if fields.unnamed.len() == 1 && names_side_effect_failure(&fields.unnamed[0].ty) =>
        {
            Ok(SideEffectShape::Field)
        }
        _ => Err(syn::Error::new_spanned(
            &variant.fields,
            "after_side_effect takes a unit variant or a variant with one SideEffectFailure field, such as Interrupted(SideEffectFailure)",
        )),
    }
}

fn names_side_effect_failure(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    path.qself.is_none()
        && path.path.segments.last().is_some_and(|segment| {
            segment.ident == "SideEffectFailure" && segment.arguments.is_none()
        })
}

const SERVICE_UNAVAILABLE: u16 = 503;

/// 范围内的数字 `StatusCode::from_u16` 都接受，展开后的转换因此不会落到兜底的 500。
fn parse_status(value: &LitInt) -> syn::Result<u16> {
    match value.base10_parse::<u16>() {
        Ok(status) if (400..=599).contains(&status) => Ok(status),
        _ => Err(syn::Error::new_spanned(
            value,
            "call_failure status must be a 4xx or 5xx HTTP status such as 404 or 422",
        )),
    }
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
