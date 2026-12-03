mod attrs;
mod generics;
mod http;
mod kind;
mod name;
mod position;
mod rules;
mod signature;

use crate::support::procedure_path;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{ItemFn, LitStr};

pub(crate) use kind::{expand_mutation, expand_query, expand_subscription, Kind};

fn expand(kind: Kind, attr: TokenStream, item: TokenStream) -> TokenStream {
    let path = match procedure_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let function = syn::parse_macro_input!(item as ItemFn);
    match attrs::parse(kind, attr).and_then(|args| generate(kind, &args, &function, &path.private))
    {
        Ok(tokens) => tokens.into(),
        Err(error) => kind::fallback(&function, error),
    }
}

fn generate(
    kind: Kind,
    args: &attrs::Args,
    function: &ItemFn,
    private: &Tokens,
) -> syn::Result<Tokens> {
    let label = kind.attribute();
    let resident = match &args.position {
        Some(attrs::Position::Resident { ty, .. }) => Some(ty),
        _ => None,
    };
    let parts = signature::classify(label, &function.sig, resident.is_some())?;
    rules::check(kind, args, &parts, function)?;
    http::check_status(kind, args.http.as_ref(), args.http_status.as_ref())?;
    let ident = &function.sig.ident;
    let name = args
        .name
        .as_ref()
        .map(LitStr::value)
        .unwrap_or_else(|| ident.to_string());
    name::check(&name).map_err(|message| syn::Error::new(ident.span(), message))?;
    let vis = &function.vis;
    let docs: Vec<_> = function
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .collect();
    let local: Vec<_> = function
        .attrs
        .iter()
        .filter(|attr| !attr.path().is_ident("doc"))
        .collect();
    let description = kind::description(function);
    let mut body_sig = function.sig.clone();
    body_sig.ident = format_ident!("__kxed_body");
    let block = &function.block;
    let output = parts.output;
    let ctx = &parts.ctx;
    let (input_type, fields, call) = shape(&parts);
    let placed = position::expand(args.position.as_ref(), kind, &name, &parts)?;
    let state = parts
        .state
        .as_ref()
        .zip(resident)
        .map(|(state, ty)| quote!(#state: &mut #ty,));
    let input_generics = parts
        .input
        .as_ref()
        .map(|(_, ty)| generics::arguments(ty))
        .unwrap_or_default();
    let body_ok = generics::ok_type(output).filter(|_| !placed.wrapped);
    let output_generics = body_ok.map(generics::arguments).unwrap_or_default();
    let named = |root: Option<&syn::Type>| match root {
        Some(ty) => quote!(__p::name_root::<#ty>(schema)),
        None => quote!(schema),
    };
    let input_root = named(
        parts
            .input
            .as_ref()
            .filter(|_| parts.bound.is_none())
            .and_then(|(_, ty)| generics::named_root(ty)),
    );
    let output_root = named(body_ok.and_then(generics::named_root));
    let position_variant = match &args.position {
        None => quote!(Local),
        Some(attrs::Position::Dispatch) => quote!(Dispatch),
        Some(attrs::Position::Task(_)) => quote!(Task),
        Some(attrs::Position::Resident { .. }) => quote!(Resident),
    };
    let placed_items = &placed.items;
    let placed_invoke = &placed.invoke;
    let placed_output = &placed.output;
    let can = groups(&args.can);
    let admit = match &parts.bound {
        Some((_, bound)) => quote! {
            |ctx, keys, checks| __p::admit_bound::<#bound>(ctx, keys, __KXED_CAN, checks)
        },
        None => quote!(__p::admit_unbound),
    };
    let variant = kind.variant();
    let http_route = http::tokens(args.http.as_ref(), args.http_status.as_ref());
    let bind = parts.bound.is_some();
    let internal = args.internal;
    let public = args.public;
    let roles = groups(&args.roles);
    let permissions = groups(&args.permissions);
    let layers = layers(args);
    let idempotent = kind != Kind::Mutation || args.idempotent;
    let recent_auth = match args.recent_auth {
        Some(seconds) => {
            quote!(::core::option::Option::Some(::core::time::Duration::from_secs(#seconds)))
        }
        None => quote!(::core::option::Option::None),
    };
    let errors = &args.errors;
    let governance = args.governance_tokens();
    let delivery = args.delivery.clone().unwrap_or_else(|| quote!(Ordered));
    let event = match &args.topic {
        None => quote!(::core::option::Option::None),
        Some(topic) => {
            let name = match &args.emits {
                Some(ty) => quote!(|| __p::event_name_of::<#ty>()),
                None => {
                    quote!(|| __p::event_name_of::<<__KxedOutput as __p::StreamElement>::Item>())
                }
            };
            quote!(::core::option::Option::Some(__p::EventRegistration { name: #name, topic: #topic, delivery: __p::Delivery::#delivery }))
        }
    };
    let stream_rule = (kind == Kind::Subscription).then(|| {
        quote_spanned! {output.span()=>
            #[allow(dead_code)]
            struct __KxedSubscriptionMustStream<T: __p::SubscriptionOutput>(T);
            #[allow(dead_code)]
            struct __KxedSubscriptionGuard(__KxedSubscriptionMustStream<__KxedOutput>);
        }
    });
    // 快照在 body 建立订阅之后、事件合并之前读取，由 `with_events` 放在合成流的第一帧；重连时同一函数重跑。
    let snapshot = match &args.snapshot {
        Some(snapshot) if kind == Kind::Subscription => quote! {
            {
                fn __kxed_snapshot(
                    __kxed_ctx: #private::AppCtx,
                ) -> __p::__BoxFuture<'static, ::core::result::Result<__p::__Value, #private::AppErr>> {
                    ::std::boxed::Box::pin(async move {
                        let snapshot = #snapshot(&__kxed_ctx).await?;
                        __p::encode_snapshot(snapshot)
                    })
                }
                ::core::option::Option::Some(__kxed_snapshot as __p::SnapshotRead)
            }
        },
        _ => quote!(::core::option::Option::None),
    };
    Ok(quote! {
        #(#docs)*
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, Debug)]
        #vis struct #ident;

        const _: () = {
            use #private::procedure as __p;
            #(#local)*
            #body_sig #block

            type __KxedBody = <#output as __p::ProcedureReturn>::Ok;
            type __KxedOutput = #placed_output;
            type __KxedInput = #input_type;
            #stream_rule

            async fn __kxed_run(
                #ctx: &#private::AppCtx,
                #state
                input: __KxedInput,
                checks: __p::Checks,
            ) -> ::core::result::Result<__KxedBody, #private::AppErr> {
                let _ = checks;
                #call
            }

            #placed_items

            fn __kxed_input_schema() -> __p::__Value {
                let schema = __p::with_generics(__p::schema_of::<__KxedInput>(), &[#(__p::component::<#input_generics>),*]);
                #input_root
            }

            fn __kxed_output_schema() -> __p::__Value {
                let schema = __p::with_generics(<__KxedOutput as __p::OutputShape>::schema(), &[#(__p::component::<#output_generics>),*]);
                #output_root
            }

            static __KXED_DESCRIPTOR: __p::ProcedureDescriptor = __p::ProcedureDescriptor {
                name: #name,
                kind: __p::ProcedureKind::#variant,
                http: #http_route,
                stream: <__KxedOutput as __p::OutputShape>::STREAM,
                bind: #bind,
                internal: #internal,
                public: #public,
                position: __p::Position::#position_variant,
                description: #description,
                source: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#ident)),
                input: __kxed_input_schema,
                output: __kxed_output_schema,
                fields: #fields,
                access: __p::Access { roles: #roles, permissions: #permissions, can: __KXED_CAN },
                layers: #layers,
                idempotent: #idempotent,
                recent_auth: #recent_auth,
                errors: &[#(#errors),*],
                delivery: __p::Delivery::#delivery,
                event: #event,
                snapshot: #snapshot,
                governance: #governance,
            };

            impl __p::Procedure for #ident {
                type Input = __KxedInput;
                type Output = __KxedOutput;

                fn descriptor() -> &'static __p::ProcedureDescriptor {
                    &__KXED_DESCRIPTOR
                }

                fn invoke(
                    __kxed_ctx: &#private::AppCtx,
                    input: Self::Input,
                    checks: __p::Checks,
                ) -> __p::__BoxFuture<'_, ::core::result::Result<Self::Output, #private::AppErr>> {
                    #placed_invoke
                }
            }

            const __KXED_CAN: &[&[&str]] = #can;

            impl ::core::convert::From<#ident> for &'static str {
                fn from(_: #ident) -> Self {
                    #name
                }
            }

            __p::__inventory::submit! {
                __p::ProcedureRegistration {
                    descriptor: &__KXED_DESCRIPTOR,
                    call: __p::json_call::<#ident>,
                    admit: #admit,
                    validate: __p::json_validate::<#ident>,
                }
            }
        };
    })
}

fn shape(parts: &signature::Parts<'_>) -> (Tokens, Tokens, Tokens) {
    let authorize = quote! {
        if checks.policy {
            __p::authorize_bound(ctx_ref, __KXED_CAN, __p::ProcedureBind::resource(&bound)).await?;
        }
    };
    let ctx = &parts.ctx;
    let state = parts.state.as_ref().map(|state| quote!(, #state));
    match (&parts.bound, &parts.input) {
        (None, None) => (
            quote!(()),
            quote!(None),
            quote! { let () = input; __kxed_body(#ctx #state).await },
        ),
        (None, Some((_, ty))) => (
            quote!(#ty),
            quote!(None),
            quote! { __kxed_body(#ctx #state, input).await },
        ),
        (Some((_, bound)), None) => (
            quote!(__p::Id<<#bound as __p::ProcedureBind>::Key>),
            quote!(None),
            quote! {
                let ctx_ref = #ctx;
                let bound = <#bound as __p::ProcedureBind>::bind(ctx_ref, input.into_inner()).await?;
                #authorize
                __kxed_body(#ctx #state, bound).await
            },
        ),
        (Some((_, bound)), Some((_, ty))) => (
            quote!(__p::WithId<<#bound as __p::ProcedureBind>::Key, #ty>),
            quote!(Some(__p::schema_of::<#ty> as fn() -> __p::__Value)),
            quote! {
                let ctx_ref = #ctx;
                let (id, input) = input.into_parts();
                let bound = <#bound as __p::ProcedureBind>::bind(ctx_ref, id).await?;
                #authorize
                __kxed_body(#ctx #state, bound, input).await
            },
        ),
    }
}

fn groups(groups: &[Vec<LitStr>]) -> Tokens {
    let groups = groups.iter().map(|group| quote!(&[#(#group),*]));
    quote!(&[#(#groups),*])
}

fn layers(args: &attrs::Args) -> Tokens {
    let Some(quota) = &args.rate_limit else {
        return quote!(&[]);
    };
    quote! {{
        fn __kxed_rate_limit() -> &'static (dyn ::core::any::Any + ::core::marker::Send + ::core::marker::Sync) {
            static ARGUMENT: ::std::sync::LazyLock<::std::boxed::Box<dyn ::core::any::Any + ::core::marker::Send + ::core::marker::Sync>> =
                ::std::sync::LazyLock::new(|| ::std::boxed::Box::new(#quota));
            &**ARGUMENT
        }
        &[__p::LayerUse { name: "rate_limit", argument: __kxed_rate_limit }]
    }}
}
