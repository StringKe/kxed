use crate::support::{add_serde_derives, event_path, reject_arguments};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{parse_macro_input, FnArg, ItemFn, ItemStruct};

pub(crate) fn expand_event(_attr: TokenStream, item: TokenStream) -> TokenStream {
    if let Some(error) = reject_arguments(_attr, "event") {
        return error;
    }
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input = add_serde_derives(parse_macro_input!(item as ItemStruct), &capability);
    let event = &capability.tokens;
    let name = &input.ident;
    let name_str = name.to_string();
    let identity = quote! { concat!(module_path!(), "::", stringify!(#name)) };
    let json_fn = format_ident!("__kxed_json_{name}");
    let expanded = quote! {
        #input
        impl #event::Event for #name {
            const IDENTITY: &'static str = #identity;
            const KIND: &'static str = #name_str;
        }
        impl #name {
            pub fn emit(self) -> ::std::result::Result<(), #event::Reject> {
                <Self as #event::Event>::emit(self)
            }
        }
        fn #json_fn(bytes: &[u8]) -> ::std::result::Result<#event::Bytes, #event::EventJsonError> {
            let value = #event::postcard_from::<#name>(bytes)
                .ok_or(#event::EventJsonError::Decode)?;
            #event::event_json_result(#name_str, &value)
        }
        #event::__inventory::submit! {
            #event::EventCodecReg {
                identity: #identity,
                codec: #event::__event_codec(#identity),
                json: #json_fn,
            }
        }
    };
    expanded.into()
}

pub(crate) fn expand_on(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let event = &capability.tokens;
    let ev: syn::Path = match syn::parse(attr) {
        Ok(event) => event,
        Err(error) => return error.to_compile_error().into(),
    };
    let input = parse_macro_input!(item as ItemFn);
    if input.sig.asyncness.is_none() {
        return syn::Error::new_spanned(&input.sig, "#[on] requires an async function")
            .to_compile_error()
            .into();
    }
    if input.sig.inputs.len() != 1 || !matches!(input.sig.inputs.first(), Some(FnArg::Typed(_))) {
        return syn::Error::new_spanned(
            &input.sig.inputs,
            "#[on(Event)] requires exactly one event argument",
        )
        .to_compile_error()
        .into();
    }
    let returns_unit = match &input.sig.output {
        syn::ReturnType::Default => true,
        syn::ReturnType::Type(_, output) => {
            matches!(&**output, syn::Type::Tuple(tuple) if tuple.elems.is_empty())
        }
    };
    if !returns_unit {
        return syn::Error::new_spanned(
            &input.sig.output,
            "#[on(Event)] handler must return `()`; omit the return type or use `-> ()`",
        )
        .to_compile_error()
        .into();
    }
    let fname = &input.sig.ident;
    let reg_fn = syn::Ident::new(&format!("__kxed_on_{fname}"), fname.span());
    let expanded = quote! {
        #input
        fn #reg_fn(bytes: #event::Bytes) -> #event::OnFut {
            Box::pin(async move {
                match #event::postcard_from::<#ev>(&bytes) {
                    Some(event) => {
                        #fname(event).await;
                        #event::EventOnOutcome::Handled
                    }
                    None => #event::EventOnOutcome::DecodeRejected,
                }
            })
        }
        #event::__inventory::submit! {
            #event::EventOn {
                identity: <#ev as #event::Event>::IDENTITY,
                call: #reg_fn,
            }
        }
    };
    expanded.into()
}
