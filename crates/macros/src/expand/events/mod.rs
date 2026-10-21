use crate::support::shape::{fingerprint, struct_body};
use crate::support::wire::{
    declaration_source, default_name, is_removed_argument, parse_name, removed_argument,
};
use crate::support::{add_serde_derives, event_path, set_once};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{parse_macro_input, ItemStruct, LitStr};

mod on;

pub(crate) use on::expand_on;

#[derive(Default)]
struct EventArgs {
    name: Option<LitStr>,
}

/// `name` 同时是跨进程声明名与 WebSocket 信封的 kind。
pub(crate) fn expand_event(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let args = match parse_args(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let input = parse_macro_input!(item as ItemStruct);
    let shape = fingerprint("event", &struct_body(&input));
    let input = add_serde_derives(input, &capability);
    let private = &capability.private;
    let ident = &input.ident;
    let name = default_name(args.name.as_ref(), ident);
    let explicit = args.name.is_some();
    let source = declaration_source(ident);
    let json_fn = format_ident!("__kxed_json_{ident}");
    let expanded = quote! {
        #input
        impl #private::Event for #ident {
            const NAME: &'static str = #name;
        }
        impl #ident {
            #[doc(hidden)]
            pub const __KXED_EVENT_SHAPE: u64 = #shape;
        }
        fn #json_fn(bytes: &[u8]) -> ::std::result::Result<#private::Bytes, #private::EventJsonError> {
            let value = #private::decode_payload::<#ident>(bytes)
                .ok_or(#private::EventJsonError::Decode)?;
            #private::event_json_result(<#ident as #private::Event>::NAME, &value)
        }
        #private::__inventory::submit! {
            #private::EventCodecRegistration {
                name: <#ident as #private::Event>::NAME,
                explicit: #explicit,
                source: #source,
                codec: #private::__event_codec(<#ident as #private::Event>::NAME),
                json: #json_fn,
            }
        }
        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Event,
                identity: <#ident as #private::Event>::NAME,
                version: 1,
                shape: #ident::__KXED_EVENT_SHAPE,
            }
        }
    };
    expanded.into()
}

fn parse_args(attr: TokenStream) -> syn::Result<EventArgs> {
    let mut args = EventArgs::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let value = parse_name("event", &meta)?;
            set_once("event", &mut args.name, value, &meta)
        } else if is_removed_argument(&meta) {
            Err(removed_argument("event", &meta))
        } else {
            Err(meta.error("unsupported #[event] argument; expected name = \"..\""))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(args)
}
