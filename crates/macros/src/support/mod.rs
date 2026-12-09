pub(crate) mod context;
pub(crate) mod doc;
pub(crate) mod duration;
mod paths;
pub(crate) mod shape;
pub(crate) mod ty;
pub(crate) mod wire;

pub(crate) use paths::*;

use syn::parse::Parser;
use syn::{parse_quote, punctuated::Punctuated, Attribute, ItemStruct, Meta, Token};

pub(crate) fn parse_integer<T>(
    attribute: &str,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let value: syn::LitInt = meta.value()?.parse()?;
    value.base10_parse().map_err(|_| {
        syn::Error::new_spanned(
            &value,
            format!(
                "invalid #[{attribute}] {} integer; write an unsigned decimal that fits in {}",
                argument_name(meta),
                std::any::type_name::<T>()
            ),
        )
    })
}

pub(crate) fn set_once<T>(
    attribute: &str,
    slot: &mut Option<T>,
    value: T,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<()> {
    if slot.replace(value).is_some() {
        let name = argument_name(meta);
        Err(meta.error(format!(
            "duplicate #[{attribute}] argument `{name}`; keep a single `{name} = ..`"
        )))
    } else {
        Ok(())
    }
}

/// 无值标志的重复报错不提示 `name = ..`，否则与「takes no value」的报错互相矛盾。
pub(crate) fn set_flag_once<T>(
    attribute: &str,
    slot: &mut Option<T>,
    value: T,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<()> {
    if slot.replace(value).is_some() {
        let name = argument_name(meta);
        Err(meta.error(format!(
            "duplicate #[{attribute}] argument `{name}`; keep a single `{name}`"
        )))
    } else {
        Ok(())
    }
}

fn argument_name(meta: &syn::meta::ParseNestedMeta<'_>) -> String {
    meta.path
        .get_ident()
        .map(ToString::to_string)
        .unwrap_or_else(|| "argument".to_owned())
}

fn has_derive(input: &ItemStruct, derive_name: &str) -> bool {
    input.attrs.iter().any(|attr| {
        if !attr.path().is_ident("derive") {
            return false;
        }
        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == derive_name)
            {
                found = true;
            }
            Ok(())
        });
        found
    })
}

pub(crate) fn has_serde_crate_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("serde") {
            return false;
        }
        let Meta::List(list) = &attr.meta else {
            return false;
        };
        Punctuated::<Meta, Token![,]>::parse_terminated
            .parse2(list.tokens.clone())
            .is_ok_and(|items| items.iter().any(|meta| meta.path().is_ident("crate")))
    })
}

/// 只接受末段为 `AppCtx` 的路径引用（如 `&kxed::AppCtx`）：别名或其他类型在宏里报一条错，而不是让 rustc 在展开后报出方向相反的类型错误。
pub(crate) fn is_app_ctx(ty: &syn::Type) -> bool {
    is_context(ty, "AppCtx")
}

pub(crate) fn is_context(ty: &syn::Type, name: &str) -> bool {
    let syn::Type::Reference(reference) = ty else {
        return false;
    };
    if reference.mutability.is_some() {
        return false;
    }
    let syn::Type::Path(path) = &*reference.elem else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == name && segment.arguments.is_none())
}

pub(crate) fn add_serde_derives(mut input: ItemStruct, facade: &CratePath) -> ItemStruct {
    let path = &facade.private;
    let has_serialize = has_derive(&input, "Serialize");
    let has_deserialize = has_derive(&input, "Deserialize");
    match (has_serialize, has_deserialize) {
        (false, false) => input.attrs.push(parse_quote!(
            #[derive(#path::__serde::Serialize, #path::__serde::Deserialize)]
        )),
        (false, true) => input
            .attrs
            .push(parse_quote!(#[derive(#path::__serde::Serialize)])),
        (true, false) => input
            .attrs
            .push(parse_quote!(#[derive(#path::__serde::Deserialize)])),
        (true, true) => {}
    }
    if !has_serde_crate_attr(&input.attrs) {
        let serde = facade.serde();
        input.attrs.push(parse_quote!(#[serde(crate = #serde)]));
    }
    input
}
