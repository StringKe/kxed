mod attrs;
mod signature;

use crate::support::facade_path;
use crate::support::shape::{fingerprint, return_text, type_text};
use attrs::{name_instrument_span, parse_attr, split_attrs};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use signature::{classify, is_app_ctx, CALLER_CTX};
use syn::ext::IdentExt;
use syn::{parse_macro_input, FnArg, ItemFn, Pat};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = match parse_attr(attr) {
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
    let signature = match classify(sig) {
        Ok(signature) => signature,
        Err(error) => return error.to_compile_error().into(),
    };
    let name = &sig.ident;
    let version = args.version;
    let identity = match &args.identity {
        Some(identity) => quote! { #identity },
        None => quote! { concat!(module_path!(), "::", stringify!(#name)) },
    };
    let kind = match args.kind {
        Some(kind) => quote! { #kind },
        None => quote! { #kxed::__task_kind_of(#identity) },
    };
    let shape = fingerprint(
        "dispatch",
        &format!(
            "args={};ret={};",
            signature
                .wire
                .iter()
                .map(|(_, ty)| type_text(Some(*ty)))
                .collect::<Vec<_>>()
                .join(","),
            return_text(&sig.output)
        ),
    );
    let bare = name.unraw();
    let local_name = format_ident!("__kxed_local_{bare}");
    let reg_fn = format_ident!("__kxed_dispatch_{bare}");
    let upper = bare.to_string().to_uppercase();
    let kind_const = format_ident!("__KXED_DISPATCH_KIND_{upper}");
    let version_const = format_ident!("__KXED_DISPATCH_VERSION_{upper}");
    let identity_const = format_ident!("__KXED_DISPATCH_IDENTITY_{upper}");
    let shape_const = format_ident!("__KXED_DISPATCH_SHAPE_{upper}");
    let (public_attrs, local_attrs) = split_attrs(&input.attrs);
    let mut local_fn = input.clone();
    local_fn.attrs = local_attrs
        .into_iter()
        .map(|attr| name_instrument_span(attr, &bare.to_string()))
        .collect();
    local_fn.vis = syn::Visibility::Inherited;
    local_fn.sig.ident = local_name.clone();
    let caller = format_ident!("{CALLER_CTX}");
    let mut public_sig = sig.clone();
    public_sig.inputs = std::mem::take(&mut public_sig.inputs)
        .into_iter()
        .filter(|argument| !matches!(argument, FnArg::Typed(typed) if is_app_ctx(&typed.ty)))
        .collect();
    for argument in &mut public_sig.inputs {
        if let FnArg::Typed(argument) = argument {
            if let Pat::Ident(binding) = &mut *argument.pat {
                binding.mutability = None;
                binding.by_ref = None;
            }
        }
    }
    public_sig
        .inputs
        .insert(0, syn::parse_quote!(#caller: &#kxed::AppCtx));

    let arg_names: Vec<&syn::Ident> = signature.wire.iter().map(|(ident, _)| ident).collect();
    let arg_ty = match signature.wire.as_slice() {
        [] => quote! { () },
        [(_, ty)] => quote! { #ty },
        wire => {
            let tys = wire.iter().map(|(_, ty)| ty);
            quote! { (#(#tys),*) }
        }
    };
    let (payload_expr, decoded_pattern) = match arg_names.as_slice() {
        [] => (quote! { () }, quote! { () }),
        [single] => (quote! { #single }, quote! { #single }),
        names => (quote! { (#(#names),*) }, quote! { (#(#names),*) }),
    };
    let call_args = &signature.call_args;
    let remote_call = quote! {{
        let #decoded_pattern = decoded;
        #local_name(#(#call_args),*).await
    }};
    // handler 拿到的是执行进程的上下文，不带调用方的 request scope：本机执行与远端执行看到的相同。
    let (ctx_remote, local_state, ctx_local) = match &signature.ctx {
        Some(ctx) => (
            quote! { let #ctx = __kxed_app; },
            quote! { let __kxed_state = #caller.app_state(); },
            quote! { let #ctx = #kxed::AppCtx::new(__kxed_state); },
        ),
        None => (quote! { let _ = __kxed_app; }, quote! {}, quote! {}),
    };
    // 本机执行不构造信封，但参数与应答仍经 postcard 往返，帧上限和操作者作用域与远端相同。
    let expanded = quote! {
        const #kind_const: u16 = #kind;
        const #version_const: u32 = #version;
        const #identity_const: &'static str = #identity;
        const #shape_const: u64 = #shape;
        #local_fn
        fn #reg_fn(__kxed_app: #kxed::AppCtx, bytes: #kxed::Bytes) ->::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::std::result::Result<#kxed::Bytes, #kxed::AskHandlerError>> + Send>> {
            Box::pin(async move {
                let decoded = #kxed::postcard_from::<#arg_ty>(&bytes)
                    .ok_or_else(|| #kxed::AskHandlerError::from(#kxed::Bytes::from_static(b"decode")))?;
                #ctx_remote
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
        #kxed::__inventory::submit! {
            #kxed::__WireShape {
                surface: #kxed::__WireSurface::Dispatch,
                identity: #identity_const,
                version: #version_const,
                shape: #shape_const,
            }
        }
        #(#public_attrs)*
        #vis #public_sig {
            let __kxed_route = match #kxed::dispatch_route(#caller) {
                Ok(route) => route,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            let __kxed_deadline = __kxed_route.deadline();
            if __kxed_route.is_local() {
                #local_state
                #[allow(unused_variables)]
                let __kxed_call = move |decoded: #arg_ty| async move {
                    #ctx_local
                    #remote_call
                };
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
                    None => Err(::std::convert::From::from(#kxed::DispatchError::ReplyUndecodable)),
                },
                Err(e) => Err(::std::convert::From::from(e)),
            }
        }
    };
    expanded.into()
}
