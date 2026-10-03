use proc_macro::TokenStream;
use proc_macro2::Span;
use proc_macro_crate::{crate_name, FoundCrate};
use quote::quote;
use syn::parse::Parser;
use syn::{parse_quote, punctuated::Punctuated, Ident, ItemStruct, LitStr, Meta, Token};

const FACADE_PACKAGE: &str = "kxed";
const EVENT_PACKAGE: &str = "kxed-event";
const TASK_PACKAGE: &str = "kxed-task";
const RESIDENT_PACKAGE: &str = "kxed-resident";

pub(crate) struct CratePath {
    pub(crate) tokens: proc_macro2::TokenStream,
    serde: LitStr,
}

pub(crate) fn facade_path() -> Result<CratePath, TokenStream> {
    dependency_path(FACADE_PACKAGE).map_err(|error| {
        syn::Error::new(
            Span::call_site(),
            format!("kxed macro requires the kxed facade dependency: {error}"),
        )
        .to_compile_error()
        .into()
    })
}

pub(crate) fn event_path() -> Result<CratePath, TokenStream> {
    let event_error = match dependency_path(EVENT_PACKAGE) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(FACADE_PACKAGE) {
        Ok(path) => Ok(path),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("kxed Event macro requires kxed-event or kxed: {event_error}; {facade_error}"),
        )
        .to_compile_error()
        .into()),
    }
}

pub(crate) fn task_path() -> Result<CratePath, TokenStream> {
    let task_error = match dependency_path(TASK_PACKAGE) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(FACADE_PACKAGE) {
        Ok(path) => Ok(path),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("#[task] requires kxed-task or kxed: {task_error}; {facade_error}"),
        )
        .to_compile_error()
        .into()),
    }
}

/// `#[resident]` 先找直接依赖 `kxed-resident`，找不到再回退到 facade
/// `kxed`，形状与 [`task_path`] 完全一致，使 `kxed-resident` 自己的测试
/// 与依赖 facade 的业务 crate 都能直接使用宏。
pub(crate) fn resident_path() -> Result<CratePath, TokenStream> {
    let resident_error = match dependency_path(RESIDENT_PACKAGE) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(FACADE_PACKAGE) {
        Ok(path) => Ok(path),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("#[resident] requires kxed-resident or kxed: {resident_error}; {facade_error}"),
        )
        .to_compile_error()
        .into()),
    }
}

fn dependency_path(package: &'static str) -> Result<CratePath, proc_macro_crate::Error> {
    let found = crate_name(package)?;
    let (tokens, serde) = match found {
        FoundCrate::Itself => itself_path(package),
        FoundCrate::Name(name) => {
            let rust_name = name.replace('-', "_");
            let ident = Ident::new(&rust_name, Span::call_site());
            (quote!(::#ident), format!("::{rust_name}::__serde"))
        }
    };
    Ok(CratePath {
        tokens,
        serde: LitStr::new(&serde, Span::call_site()),
    })
}

fn itself_path(package: &'static str) -> (proc_macro2::TokenStream, String) {
    let rust_name = package.replace('-', "_");
    let library_target = std::env::var("CARGO_CRATE_NAME").is_ok_and(|name| name == rust_name)
        && std::env::var_os("CARGO_BIN_NAME").is_none();
    if library_target {
        (quote!(crate), "crate::__serde".to_owned())
    } else {
        // integration、example 和 bin target 通过 package 的 library 名称回到同一 crate。
        let ident = Ident::new(&rust_name, Span::call_site());
        (quote!(::#ident), format!("::{rust_name}::__serde"))
    }
}

pub(crate) fn parse_integer<T>(
    attribute: &str,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let value: syn::LitInt = meta.value()?.parse()?;
    value
        .base10_parse()
        .map_err(|_| syn::Error::new_spanned(value, format!("invalid #[{attribute}] integer")))
}

pub(crate) fn parse_version(
    attribute: &str,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<u32> {
    let literal: syn::LitInt = meta.value()?.parse()?;
    let version = literal.base10_parse::<u32>().map_err(|_| {
        syn::Error::new_spanned(&literal, format!("invalid #[{attribute}] integer"))
    })?;
    if version == 0 {
        return Err(syn::Error::new_spanned(
            &literal,
            format!("#[{attribute}] version must start at 1"),
        ));
    }
    Ok(version)
}

pub(crate) fn set_once<T>(
    attribute: &str,
    slot: &mut Option<T>,
    value: T,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<()> {
    if slot.replace(value).is_some() {
        Err(meta.error(format!("duplicate #[{attribute}] argument")))
    } else {
        Ok(())
    }
}

pub(crate) fn reject_arguments(attr: TokenStream, attribute: &str) -> Option<TokenStream> {
    if attr.is_empty() {
        return None;
    }
    let tokens = proc_macro2::TokenStream::from(attr);
    Some(
        syn::Error::new_spanned(tokens, format!("#[{attribute}] does not accept arguments"))
            .to_compile_error()
            .into(),
    )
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

fn has_serde_crate_attr(input: &ItemStruct) -> bool {
    input.attrs.iter().any(|attr| {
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

pub(crate) fn add_serde_derives(mut input: ItemStruct, facade: &CratePath) -> ItemStruct {
    let path = &facade.tokens;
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
    if !has_serde_crate_attr(&input) {
        let serde = &facade.serde;
        input.attrs.push(parse_quote!(#[serde(crate = #serde)]));
    }
    input
}
