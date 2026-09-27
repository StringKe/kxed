use crate::support::facade_path;
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::{parse_macro_input, FnArg, ItemFn, LitInt, Pat, PatType};

/// 版本从 1 起算，与 `#[event]` 同一条规则：改动参数或返回形状的人必须显式写
/// `version = N` 抬升，否则滚动升级期两侧同一个 kind 会互相错解。
const FIRST_VERSION: u32 = 1;

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let (explicit_kind, version) = match parse_attr(attr) {
        Ok(parsed) => parsed,
        Err(error) => return error.to_compile_error().into(),
    };
    let facade = match facade_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let kxed = &facade.tokens;
    let input = parse_macro_input!(item as ItemFn);
    let vis = &input.vis;
    let sig = &input.sig;
    if sig.asyncness.is_none() {
        return syn::Error::new_spanned(sig, "#[dispatch] requires an async function")
            .to_compile_error()
            .into();
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return syn::Error::new_spanned(
            &sig.generics,
            "#[dispatch] does not support generic parameters",
        )
        .to_compile_error()
        .into();
    }
    if sig.constness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
    {
        return syn::Error::new_spanned(
            sig,
            "#[dispatch] requires a safe, non-const Rust async function",
        )
        .to_compile_error()
        .into();
    }
    for argument in &sig.inputs {
        match argument {
            FnArg::Receiver(receiver) => {
                return syn::Error::new_spanned(
                    receiver,
                    "#[dispatch] is only supported on free functions without self",
                )
                .to_compile_error()
                .into()
            }
            FnArg::Typed(argument) if !matches!(&*argument.pat, Pat::Ident(ident) if ident.subpat.is_none()) => {
                return syn::Error::new_spanned(
                    &argument.pat,
                    "#[dispatch] arguments must use simple identifier patterns",
                )
                .to_compile_error()
                .into()
            }
            FnArg::Typed(_) => {}
        }
    }
    let name = &sig.ident;
    let identity = quote! { concat!(module_path!(), "::", stringify!(#name)) };
    let kind = match explicit_kind {
        Some(kind) => quote! { #kind },
        None => quote! { #kxed::__task_kind_of(#identity) },
    };
    let bare = name.unraw();
    let local_name = format_ident!("__kxed_local_{bare}");
    let reg_fn = format_ident!("__kxed_dispatch_{bare}");
    let upper = bare.to_string().to_uppercase();
    let kind_const = format_ident!("__KXED_DISPATCH_KIND_{upper}");
    let version_const = format_ident!("__KXED_DISPATCH_VERSION_{upper}");
    let identity_const = format_ident!("__KXED_DISPATCH_IDENTITY_{upper}");
    let (public_attrs, local_attrs) = split_attrs(&input.attrs);
    let mut local_fn = input.clone();
    local_fn.attrs = local_attrs
        .into_iter()
        .map(|attr| name_instrument_span(attr, &bare.to_string()))
        .collect();
    local_fn.vis = syn::Visibility::Inherited;
    local_fn.sig.ident = local_name.clone();
    let mut public_sig = sig.clone();
    for argument in &mut public_sig.inputs {
        if let FnArg::Typed(argument) = argument {
            if let Pat::Ident(binding) = &mut *argument.pat {
                binding.mutability = None;
                binding.by_ref = None;
            }
        }
    }

    let typed: Vec<&PatType> = sig
        .inputs
        .iter()
        .filter_map(|a| match a {
            FnArg::Typed(pt) => Some(pt),
            _ => None,
        })
        .collect();
    let arg_names: Vec<syn::Ident> = typed
        .iter()
        .filter_map(|pt| match &*pt.pat {
            Pat::Ident(p) => Some(p.ident.clone()),
            _ => None,
        })
        .collect();
    let arg_ty = match typed.len() {
        0 => quote! { () },
        1 => {
            let ty = &typed[0].ty;
            quote! { #ty }
        }
        _ => {
            let tys = typed.iter().map(|a| &a.ty);
            quote! { (#(#tys),*) }
        }
    };
    let payload_expr = match arg_names.len() {
        0 => quote! { () },
        1 => {
            let n = &arg_names[0];
            quote! { #n }
        }
        _ => quote! { (#(#arg_names),*) },
    };
    let remote_call = match typed.len() {
        0 => quote! { #local_name().await },
        1 => quote! { #local_name(decoded).await },
        _ => quote! {{
            let (#(#arg_names),*) = decoded;
            #local_name(#(#arg_names),*).await
        }},
    };
    // 本机执行不构造信封，但参数与应答仍经 postcard 往返，帧上限和操作者作用域与远端相同。
    let expanded = quote! {
        const #kind_const: u16 = #kind;
        const #version_const: u32 = #version;
        const #identity_const: &'static str = #identity;
        #local_fn
        fn #reg_fn(bytes: #kxed::Bytes) -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::std::result::Result<#kxed::Bytes, #kxed::AskHandlerError>> + Send>> {
            Box::pin(async move {
                let decoded = #kxed::postcard_from::<#arg_ty>(&bytes)
                    .ok_or_else(|| #kxed::AskHandlerError::from(#kxed::Bytes::from_static(b"decode")))?;
                let reply = match #remote_call {
                    Ok(value) => #kxed::DispatchReply::Ok(value),
                    Err(error) => #kxed::DispatchReply::BusinessErr(error),
                };
                #kxed::dispatch_reply_bytes(#identity_const, &reply)
            })
        }
        #kxed::__inventory::submit! {
            #kxed::DispatchReg {
                kind: #kind_const,
                name: #identity_const,
                version: #version_const,
                call: #reg_fn,
            }
        }
        #(#public_attrs)*
        #vis #public_sig {
            let __kxed_route = match #kxed::dispatch_route() {
                Ok(route) => route,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            let __kxed_deadline = #kxed::dispatch_deadline();
            if __kxed_route.is_local() {
                #[allow(unused_variables)]
                let __kxed_call = move |decoded: #arg_ty| async move { #remote_call };
                return #kxed::dispatch_local_until(__kxed_route, #identity_const, #version_const, &#payload_expr, __kxed_deadline, __kxed_call).await;
            }
            let __kxed_payload = match #kxed::dispatch_request(#identity_const, #version_const, &#payload_expr) {
                Ok(payload) => payload,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            match #kxed::dispatch_remote_until(__kxed_route, #kind_const, __kxed_payload, __kxed_deadline).await {
                Ok(b) => match #kxed::postcard_from::<#kxed::DispatchReply<_, _>>(&b) {
                    Some(#kxed::DispatchReply::Ok(value)) => Ok(value),
                    Some(#kxed::DispatchReply::BusinessErr(error)) => Err(error),
                    None => Err(::std::convert::From::from(#kxed::AppErr::message("dispatch decode"))),
                },
                Err(e) => Err(::std::convert::From::from(e)),
            }
        }
    };
    expanded.into()
}

const PUBLIC_ONLY_ATTRS: [&str; 3] = ["doc", "deprecated", "must_use"];
const LINT_ATTRS: [&str; 4] = ["allow", "warn", "deny", "forbid"];

/// 公开入口是用户可见的函数，文档、弃用与 lint 属性属于它；函数体移到私有函数后，
/// 作用于函数体的属性（lint、其他属性宏）留在私有函数上。`cfg` 在宏展开之前已由 rustc 求值。
fn split_attrs(attrs: &[syn::Attribute]) -> (Vec<syn::Attribute>, Vec<syn::Attribute>) {
    let named =
        |attr: &syn::Attribute, names: &[&str]| names.iter().any(|name| attr.path().is_ident(name));
    let (public_only, local): (Vec<_>, Vec<_>) = attrs
        .iter()
        .cloned()
        .partition(|attr| named(attr, &PUBLIC_ONLY_ATTRS));
    let lints = local
        .iter()
        .filter(|attr| named(attr, &LINT_ATTRS))
        .cloned();
    (public_only.into_iter().chain(lints).collect(), local)
}

/// `#[instrument]` 缺省以函数名作 span 名，函数体移到私有函数后要补回业务函数名；显式 `name` 保持不变。
fn name_instrument_span(attr: syn::Attribute, bare: &str) -> syn::Attribute {
    let is_instrument = attr
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "instrument");
    if !is_instrument {
        return attr;
    }
    let path = attr.path().clone();
    let named = match &attr.meta {
        syn::Meta::Path(_) => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if list.tokens.is_empty() => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if !names_span(&list.tokens) => {
            let tokens = &list.tokens;
            Some(quote! { #[#path(name = #bare, #tokens)] })
        }
        _ => None,
    };
    let Some(named) = named else {
        return attr;
    };
    syn::parse::Parser::parse2(syn::Attribute::parse_outer, named)
        .ok()
        .and_then(|mut attrs| attrs.pop())
        .unwrap_or(attr)
}

fn names_span(tokens: &proc_macro2::TokenStream) -> bool {
    let mut previous_is_name = false;
    for token in tokens.clone() {
        match &token {
            proc_macro2::TokenTree::Punct(punct) if previous_is_name && punct.as_char() == '=' => {
                return true
            }
            proc_macro2::TokenTree::Ident(ident) => previous_is_name = ident == "name",
            _ => previous_is_name = false,
        }
    }
    false
}

/// `#[dispatch]`、`#[task]` 与 `#[resident]` 共用同一张 u16 kind 表，派生 kind
/// 碰撞时改函数名会连带改掉调用点，所以这里和 `#[task]` 一样支持显式 kind；
/// `version` 缺省为 `FIRST_VERSION`。
fn parse_attr(attr: TokenStream) -> syn::Result<(Option<u16>, u32)> {
    if attr.is_empty() {
        return Ok((None, FIRST_VERSION));
    }
    let mut kind = None;
    let mut version = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("kind") {
            if kind.is_some() {
                return Err(meta.error("duplicate #[dispatch] kind"));
            }
            let value: LitInt = meta.value()?.parse()?;
            kind = Some(
                value
                    .base10_parse::<u16>()
                    .map_err(|_| syn::Error::new_spanned(value, "invalid #[dispatch] kind"))?,
            );
            return Ok(());
        }
        if !meta.path.is_ident("version") {
            return Err(meta.error("unsupported #[dispatch] argument"));
        }
        if version.is_some() {
            return Err(meta.error("duplicate #[dispatch] version"));
        }
        let value: LitInt = meta.value()?.parse()?;
        let parsed = value
            .base10_parse::<u32>()
            .map_err(|_| syn::Error::new_spanned(&value, "invalid #[dispatch] version"))?;
        if parsed == 0 {
            return Err(syn::Error::new_spanned(
                &value,
                "#[dispatch] version must start at 1",
            ));
        }
        version = Some(parsed);
        Ok(())
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok((kind, version.unwrap_or(FIRST_VERSION)))
}
