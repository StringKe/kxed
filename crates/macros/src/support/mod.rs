pub(crate) mod postcard;
pub(crate) mod shape;
pub(crate) mod wire;

use proc_macro::TokenStream;
use proc_macro2::Span;
use proc_macro_crate::{crate_name, FoundCrate};
use quote::quote;
use syn::parse::Parser;
use syn::{parse_quote, punctuated::Punctuated, Attribute, Ident, ItemStruct, LitStr, Meta, Token};

const FACADE_PACKAGE: &str = "kxed";
const CORE_PACKAGE: &str = "kxed-core";
const EVENT_PACKAGE: &str = "kxed-event";
const TASK_PACKAGE: &str = "kxed-task";
const RESIDENT_PACKAGE: &str = "kxed-resident";

pub(crate) struct CratePath {
    pub(crate) tokens: proc_macro2::TokenStream,
    /// 同一路径的字符串形式，供 `serde(crate = ..)` 与 `tokio::main(crate = ..)` 这类只收字面量的参数使用。
    pub(crate) root: String,
    /// 宏展开入口所在的路径：facade 收在 `__private`，不与业务类型混在根命名空间；capability crate 仍在根路径。
    pub(crate) private: proc_macro2::TokenStream,
    private_root: String,
}

impl CratePath {
    pub(crate) fn serde(&self) -> LitStr {
        LitStr::new(
            &format!("{}::__serde", self.private_root),
            Span::call_site(),
        )
    }

    fn new(tokens: proc_macro2::TokenStream, root: String, facade: bool) -> Self {
        let (private, private_root) = if facade {
            (quote!(#tokens::__private), format!("{root}::__private"))
        } else {
            (tokens.clone(), root.clone())
        };
        Self {
            tokens,
            root,
            private,
            private_root,
        }
    }
}

pub(crate) fn facade_path() -> Result<CratePath, TokenStream> {
    dependency_path(FACADE_PACKAGE).map_err(|error| {
        syn::Error::new(
            Span::call_site(),
            format!("kxed macro requires the kxed facade dependency: {error}; add `kxed` to [dependencies]"),
        )
        .to_compile_error()
        .into()
    })
}

/// `CallFailure` 与 `FailureClass` 在 `kxed-core` 与 facade 根路径同名导出，直接依赖哪个就展开到哪个。
pub(crate) fn core_path() -> Result<CratePath, TokenStream> {
    capability_or_facade(CORE_PACKAGE, "#[derive(CallFailure)]")
}

pub(crate) fn event_path() -> Result<CratePath, TokenStream> {
    capability_or_facade(EVENT_PACKAGE, "#[event] and #[on]")
}

pub(crate) fn task_path() -> Result<CratePath, TokenStream> {
    capability_or_facade(TASK_PACKAGE, "#[task]")
}

/// 先找直接依赖的 capability crate，找不到再回退到 facade `kxed`，
/// 使 capability 自己的测试与依赖 facade 的业务 crate 都能直接使用宏。
pub(crate) fn resident_path() -> Result<CratePath, TokenStream> {
    capability_or_facade(RESIDENT_PACKAGE, "#[resident]")
}

fn capability_or_facade(package: &'static str, macros: &str) -> Result<CratePath, TokenStream> {
    let capability_error = match dependency_path(package) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(FACADE_PACKAGE) {
        Ok(path) => Ok(path),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("{macros} needs {package} or kxed: {capability_error}; {facade_error}; add one of them to [dependencies]"),
        )
        .to_compile_error()
        .into()),
    }
}

fn dependency_path(package: &'static str) -> Result<CratePath, proc_macro_crate::Error> {
    let found = crate_name(package)?;
    let facade = package == FACADE_PACKAGE;
    Ok(match found {
        FoundCrate::Itself => itself_path(package, facade),
        FoundCrate::Name(name) => external_path(&name.replace('-', "_"), facade),
    })
}

fn itself_path(package: &'static str, facade: bool) -> CratePath {
    let rust_name = package.replace('-', "_");
    let library_target = std::env::var("CARGO_CRATE_NAME").is_ok_and(|name| name == rust_name)
        && std::env::var_os("CARGO_BIN_NAME").is_none()
        && std::env::var_os("UNSTABLE_RUSTDOC_TEST_PATH").is_none();
    if library_target {
        CratePath::new(quote!(crate), "crate".to_owned(), facade)
    } else {
        // integration、example、bin target 与 rustdoc 示例通过 package 的 library 名称回到同一 crate。
        external_path(&rust_name, facade)
    }
}

fn external_path(rust_name: &str, facade: bool) -> CratePath {
    let ident = Ident::new(rust_name, Span::call_site());
    CratePath::new(quote!(::#ident), format!("::{rust_name}"), facade)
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

pub(crate) fn parse_version(
    attribute: &str,
    meta: &syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<u32> {
    let literal: syn::LitInt = meta.value()?.parse()?;
    let version = literal.base10_parse::<u32>().map_err(|_| {
        syn::Error::new_spanned(
            &literal,
            format!("invalid #[{attribute}] version; write an unsigned decimal that fits in u32"),
        )
    })?;
    if version == 0 {
        return Err(syn::Error::new_spanned(
            &literal,
            format!("#[{attribute}] version must start at 1; write version = 1 or omit it"),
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
            .is_some_and(|segment| segment.ident == "AppCtx" && segment.arguments.is_none())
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
