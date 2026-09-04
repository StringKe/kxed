use crate::support::facade_path;
use proc_macro::TokenStream;
use quote::{format_ident, quote};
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
    let local_name = format_ident!("__kxed_local_{name}");
    let reg_fn = format_ident!("__kxed_dispatch_{name}");
    let upper = name.to_string().to_uppercase();
    let kind_const = format_ident!("__KXED_DISPATCH_KIND_{upper}");
    let version_const = format_ident!("__KXED_DISPATCH_VERSION_{upper}");
    let identity_const = format_ident!("__KXED_DISPATCH_IDENTITY_{upper}");
    let mut local_fn = input.clone();
    local_fn.vis = syn::Visibility::Inherited;
    local_fn.sig.ident = local_name.clone();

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
    let local_call = quote! { #local_name(#(#arg_names),*) };
    let remote_call = match typed.len() {
        0 => quote! { #local_name().await },
        1 => quote! { #local_name(decoded).await },
        _ => quote! {{
            let (#(#arg_names),*) = decoded;
            #local_name(#(#arg_names),*).await
        }},
    };
    let mapper = match (typed.as_slice(), dispatch_result_types(&sig.output)) {
        ([argument], Some((output, error))) => {
            let input = &argument.ty;
            quote! {
                #vis mod #name {
                    use super::*;

                    pub fn mapper() -> #kxed::Mapper<#input, #output, #error> {
                        #kxed::Mapper::__new(
                            super::#kind_const,
                            super::#identity_const,
                            super::#version_const,
                            |input| Box::pin(super::#local_name(input)),
                        )
                    }
                }
            }
        }
        _ => quote! {},
    };

    let expanded = quote! {
        const #kind_const: u16 = #kind;
        const #version_const: u32 = #version;
        const #identity_const: &'static str = #identity;
        #local_fn
        #mapper
        fn #reg_fn(bytes: #kxed::Bytes) -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::std::result::Result<#kxed::Bytes, #kxed::AskHandlerError>> + Send>> {
            Box::pin(async move {
                let decoded = #kxed::postcard_from::<#arg_ty>(&bytes)
                    .ok_or_else(|| #kxed::AskHandlerError::from(#kxed::Bytes::from_static(b"decode")))?;
                let reply = match #remote_call {
                    Ok(value) => #kxed::DispatchReply::Ok(value),
                    Err(error) => #kxed::DispatchReply::BusinessErr(error),
                };
                #kxed::postcard_bytes(&reply)
                    .map_err(|_| #kxed::AskHandlerError::TooLarge)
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
        #vis #sig {
            let route = match #kxed::dispatch_route() {
                Ok(route) => route,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            let deadline = #kxed::dispatch_deadline();
            if route.is_local() {
                #kxed::dispatch_local_until(#local_call, deadline).await
            } else {
                let payload = match #kxed::postcard_bytes(&#payload_expr)
                    .and_then(|args| #kxed::dispatch_request_bytes(#identity_const, #version_const, args))
                {
                    Ok(payload) => payload,
                    Err(reject) => return Err(::std::convert::From::from(#kxed::dispatch_error_from_reject(reject))),
                };
                match #kxed::dispatch_remote_until(route, #kind_const, payload, deadline).await {
                    Ok(b) => match #kxed::postcard_from::<#kxed::DispatchReply<_, _>>(&b) {
                        Some(#kxed::DispatchReply::Ok(value)) => Ok(value),
                        Some(#kxed::DispatchReply::BusinessErr(error)) => Err(error),
                        None => Err(::std::convert::From::from(#kxed::AppErr::message("dispatch decode"))),
                    },
                    Err(e) => Err(::std::convert::From::from(e)),
                }
            }
        }
    };
    expanded.into()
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

fn dispatch_result_types(output: &syn::ReturnType) -> Option<(&syn::Type, &syn::Type)> {
    let syn::ReturnType::Type(_, ty) = output else {
        return None;
    };
    let syn::Type::Path(path) = ty.as_ref() else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Result" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    let value = types.next()?;
    let error = types.next()?;
    types.next().is_none().then_some((value, error))
}
