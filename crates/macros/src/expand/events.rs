use crate::support::postcard::reject_postcard_incompatible;
use crate::support::shape::{fingerprint, struct_body};
use crate::support::wire::{declaration_source, default_identity, parse_identity, parse_wire_name};
use crate::support::{add_serde_derives, event_path, parse_version, set_once};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::{parse_macro_input, FnArg, ItemFn, ItemStruct, LitStr};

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
    let name = &input.ident;
    let version = args.version.unwrap_or(FIRST_VERSION);
    let identity = default_identity(args.identity.as_ref(), name);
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
            let value = #event::postcard_from::<#name>(bytes)
                .ok_or(#event::EventJsonError::Decode)?;
            #event::event_json_result(<#name as #event::Event>::KIND, &value)
        }
        #event::__inventory::submit! {
            #event::EventCodecReg {
                identity: <#name as #event::Event>::IDENTITY,
                source: #source,
                kind: <#name as #event::Event>::KIND,
                version: <#name as #event::Event>::VERSION,
                codec: #event::__event_codec(<#name as #event::Event>::IDENTITY),
                json: #json_fn,
            }
        }
        #event::__inventory::submit! {
            #event::__WireShape {
                surface: #event::__WireSurface::Event,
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

pub(crate) fn expand_on(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let event = &capability.tokens;
    let (ev, once) = match parse_on_args(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let delivery = if once {
        quote!(#event::OnDelivery::Once)
    } else {
        quote!(#event::OnDelivery::EachProcess)
    };
    let input = parse_macro_input!(item as ItemFn);
    if input.sig.asyncness.is_none() {
        return syn::Error::new_spanned(
            &input.sig,
            "#[on] requires an async function; write `async fn`",
        )
        .to_compile_error()
        .into();
    }
    let arguments = input.sig.inputs.len();
    if !(1..=2).contains(&arguments)
        || input
            .sig
            .inputs
            .iter()
            .any(|argument| !matches!(argument, FnArg::Typed(_)))
    {
        return syn::Error::new_spanned(
            &input.sig.inputs,
            "#[on(Event)] takes the event and an optional AppCtx: `async fn handler(event: Event)` or `async fn handler(event: Event, ctx: AppCtx)`",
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
    let reg_fn = format_ident!("__kxed_on_{}", fname.unraw(), span = fname.span());
    let (ctx_param, call) = if arguments == 2 {
        (quote!(__kxed_ctx), quote!(#fname(event, __kxed_ctx).await))
    } else {
        (quote!(_), quote!(#fname(event).await))
    };
    let expanded = quote! {
        #input
        fn #reg_fn(bytes: #event::Bytes, #ctx_param: #event::__AppCtx) -> #event::OnFut {
            Box::pin(async move {
                match #event::postcard_from::<#ev>(&bytes) {
                    Some(event) => {
                        #call;
                        #event::EventOnOutcome::Handled
                    }
                    None => #event::EventOnOutcome::DecodeRejected,
                }
            })
        }
        #event::__inventory::submit! {
            #event::EventOn {
                identity: <#ev as #event::Event>::IDENTITY,
                version: <#ev as #event::Event>::VERSION,
                delivery: #delivery,
                call: #reg_fn,
            }
        }
    };
    expanded.into()
}

/// `#[on(Event)]` 或 `#[on(Event, once)]`；事件路径先按 `Path` 解析，非标识符的诊断与单参数形式一致。
fn parse_on_args(attr: TokenStream) -> syn::Result<(syn::Path, bool)> {
    let parser = |input: syn::parse::ParseStream| {
        let event: syn::Path = input.parse()?;
        let mut once = false;
        while !input.is_empty() {
            input.parse::<syn::Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let argument = input.call(syn::Ident::parse_any)?;
            if argument != "once" {
                return Err(syn::Error::new(
                    argument.span(),
                    "unsupported #[on] argument; expected `once`",
                ));
            }
            if once {
                return Err(syn::Error::new(
                    argument.span(),
                    "duplicate #[on] argument `once`",
                ));
            }
            once = true;
        }
        Ok((event, once))
    };
    syn::parse::Parser::parse(parser, attr)
}
