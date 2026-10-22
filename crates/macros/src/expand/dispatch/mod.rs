mod attrs;
mod reply;
mod signature;

use crate::support::facade_path;
use crate::support::shape::{fingerprint, return_text, type_text};
use crate::support::wire::{declaration_source, default_name};
use attrs::{name_instrument_span, parse_attr, split_attrs};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use reply::{reply_guard, reply_paths};
use signature::classify;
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
    let private = &facade.private;
    let input = parse_macro_input!(item as ItemFn);
    let vis = &input.vis;
    let sig = &input.sig;
    let signature = match classify(sig) {
        Ok(signature) => signature,
        Err(error) => return error.to_compile_error().into(),
    };
    let name = &sig.ident;
    let identity = default_name(args.name.as_ref(), name);
    let explicit = args.name.is_some();
    let source = declaration_source(name);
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
    let reply_module = format_ident!("__kxed_reply_{bare}");
    let upper = bare.to_string().to_uppercase();
    let key_const = format_ident!("__KXED_DISPATCH_KEY_{upper}");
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
    let mut public_sig = sig.clone();
    for (position, argument) in public_sig.inputs.iter_mut().enumerate() {
        if let FnArg::Typed(argument) = argument {
            if let Pat::Ident(binding) = &mut *argument.pat {
                binding.mutability = None;
                binding.by_ref = None;
            }
            // 调用方可以传 `&AppCtx`、`&Ws`、`&TaskCtx` 等任何持有应用上下文的值。
            if position == 0 {
                if matches!(&*argument.pat, Pat::Wild(_)) {
                    let binding = &signature.ctx;
                    *argument.pat = syn::parse_quote!(#binding);
                }
                *argument.ty = syn::parse_quote! {
                    &impl ::core::convert::AsRef<#private::AppCtx>
                };
            }
        }
    }
    let reply_guard = reply_guard(private, signature.reply);
    let reply_paths = reply_paths(private, &reply_module);
    let reply_ty = signature.reply;
    let select_path = quote! {
        #[allow(unused_imports)]
        use #reply_module::{Checked as _, Unchecked as _};
        let __kxed_path = (&#reply_module::Probe::<#reply_ty>(::core::marker::PhantomData)).path();
    };
    let caller = &signature.ctx;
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
    // handler 拿到的是执行进程的上下文，不带调用方的 request scope：本机执行与远端执行看到的相同。
    let remote_call = quote! {{
        let #decoded_pattern = decoded;
        __kxed_path.launder(#local_name(&__kxed_app, #(#arg_names),*).await)
    }};
    let local_run = match signature.ok {
        // 参数与成功值都可精确算出编码长度时免编解码往返，否则仍经一次往返，结局与远端相同。
        Some(ok) => quote! {
            {
                #[allow(unused_imports)]
                use #private::{SelectExact as _, SelectEncoded as _};
                (&__kxed_path.probe::<#arg_ty, #ok>()).select()
            }
            .run(__kxed_route, #identity_const, #version_const, #payload_expr, __kxed_deadline, __kxed_call)
            .await
        },
        None => quote! {
            #private::dispatch_local_until(__kxed_route, #identity_const, #version_const, &#payload_expr, __kxed_deadline, __kxed_call).await
        },
    };
    let expanded = quote! {
        const #key_const: u64 = #private::key_of(#identity);
        const #version_const: u32 = 1;
        const #identity_const: &'static str = #identity;
        const #shape_const: u64 = #shape;
        #reply_guard
        #reply_paths
        #local_fn
        fn #reg_fn(__kxed_app: #private::AppCtx, bytes: #private::Bytes) -> #private::DispatchFuture {
            #select_path
            Box::pin(async move {
                let decoded = #private::decode_payload::<#arg_ty>(&bytes)
                    .ok_or_else(|| #private::AskHandlerError::from(#private::Bytes::from_static(b"decode")))?;
                let reply = match #remote_call {
                    Ok(value) => #private::DispatchReply::Ok(value),
                    Err(error) => #private::DispatchReply::BusinessErr(error),
                };
                #private::dispatch_reply_bytes(#identity_const, &reply)
            })
        }
        #private::inventory::submit! {
            #private::DispatchRegistration {
                key: #key_const,
                name: #identity_const,
                explicit: #explicit,
                source: #source,
                version: #version_const,
                call: #reg_fn,
            }
        }
        #private::inventory::submit! {
            #private::WireShape {
                surface: #private::WireSurface::Dispatch,
                identity: #identity_const,
                version: #version_const,
                shape: #shape_const,
            }
        }
        #(#public_attrs)*
        #vis #public_sig {
            let __kxed_caller: &#private::AppCtx = ::core::convert::AsRef::as_ref(#caller);
            #select_path
            let __kxed_route = match #private::dispatch_route(__kxed_caller) {
                Ok(route) => route,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            let __kxed_deadline = __kxed_route.deadline();
            if __kxed_route.is_local() {
                let __kxed_state = __kxed_caller.app_state();
                #[allow(unused_variables)]
                let __kxed_call = move |decoded: #arg_ty| async move {
                    let __kxed_app = #private::AppCtx::new(__kxed_state);
                    #remote_call
                };
                return __kxed_path.restore(#local_run);
            }
            let __kxed_payload = match #private::dispatch_request(#key_const, #identity_const, #version_const, &#payload_expr) {
                Ok(payload) => payload,
                Err(error) => return Err(::std::convert::From::from(error)),
            };
            match #private::dispatch_remote_until(__kxed_route, __kxed_payload, __kxed_deadline).await {
                Ok(b) => __kxed_path.restore(match #private::decode_payload::<#private::DispatchReply<_, _>>(&b) {
                    Some(#private::DispatchReply::Ok(value)) => Ok(value),
                    Some(#private::DispatchReply::BusinessErr(error)) => Err(error),
                    None => Err(::std::convert::From::from(#private::DispatchError::ReplyUndecodable)),
                }),
                Err(e) => Err(::std::convert::From::from(e)),
            }
        }
    };
    expanded.into()
}
