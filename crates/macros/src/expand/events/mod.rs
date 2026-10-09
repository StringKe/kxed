use crate::support::postcard::reject_postcard_incompatible;
use crate::support::shape::{fingerprint, struct_body};
use crate::support::wire::{declaration_source, default_identity, parse_identity, parse_wire_name};
use crate::support::{add_serde_derives, event_path, parse_version, set_once};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{parse_macro_input, ItemStruct, LitStr};

mod on;

pub(crate) use on::expand_on;

/// 版本从 1 起算，改动 wire 形状的人必须显式写 `version = N` 抬升，
/// 否则滚动升级期新旧定义会互相错解。
const FIRST_VERSION: u32 = 1;

#[derive(Default)]
struct EventArgs {
    version: Option<u32>,
    name: Option<LitStr>,
    identity: Option<LitStr>,
}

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
    if let Err(error) = reject_postcard_incompatible(&input, "event") {
        return error.to_compile_error().into();
    }
    let shape = fingerprint("event", &struct_body(&input));
    let input = add_serde_derives(input, &capability);
    let event = &capability.tokens;
    let private = &capability.private;
    let name = &input.ident;
    let version = args.version.unwrap_or(FIRST_VERSION);
    let identity = default_identity(args.identity.as_ref(), name);
    let explicit = args.identity.is_some();
    let source = declaration_source(name);
    let kind = match &args.name {
        Some(kind) => quote!(#kind),
        None => {
            let type_name = name.to_string();
            quote!(#type_name)
        }
    };
    let json_fn = format_ident!("__kxed_json_{name}");
    let expanded = quote! {
        #input
        impl #event::Event for #name {
            const IDENTITY: &'static str = #identity;
            const KIND: &'static str = #kind;
            const VERSION: u32 = #version;
        }
        impl #name {
            #[doc(hidden)]
            pub const __KXED_EVENT_SHAPE: u64 = #shape;
        }
        fn #json_fn(bytes: &[u8]) -> ::std::result::Result<#event::Bytes, #event::EventJsonError> {
            let value = #private::postcard_from::<#name>(bytes)
                .ok_or(#event::EventJsonError::Decode)?;
            #private::event_json_result(<#name as #event::Event>::KIND, &value)
        }
        #private::__inventory::submit! {
            #private::EventCodecReg {
                identity: <#name as #event::Event>::IDENTITY,
                explicit: #explicit,
                source: #source,
                kind: <#name as #event::Event>::KIND,
                version: <#name as #event::Event>::VERSION,
                codec: #private::__event_codec(<#name as #event::Event>::IDENTITY),
                json: #json_fn,
            }
        }
        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Event,
                identity: <#name as #event::Event>::IDENTITY,
                version: <#name as #event::Event>::VERSION,
                shape: #name::__KXED_EVENT_SHAPE,
            }
        }
    };
    expanded.into()
}

fn parse_args(attr: TokenStream) -> syn::Result<EventArgs> {
    let mut args = EventArgs::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("version") {
            let value = parse_version("event", &meta)?;
            set_once("event", &mut args.version, value, &meta)
        } else if meta.path.is_ident("name") {
            let value = parse_wire_name("event", "name", &meta)?;
            set_once("event", &mut args.name, value, &meta)
        } else if meta.path.is_ident("identity") {
            let value = parse_identity("event", &meta)?;
            set_once("event", &mut args.identity, value, &meta)
        } else {
            Err(meta.error("unsupported #[event] argument; expected name, identity or version"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(args)
}
