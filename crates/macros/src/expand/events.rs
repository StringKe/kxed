use crate::support::postcard::reject_postcard_incompatible;
use crate::support::shape::{fingerprint, struct_body};
use crate::support::wire::{declaration_source, default_identity, parse_identity, parse_wire_name};
use crate::support::{add_serde_derives, event_path, is_app_ctx, parse_version, set_once};
use proc_macro::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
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

const ON_SIGNATURE: &str = "#[on(Event)] handler takes an optional `&AppCtx` and the event: `async fn handler(ctx: &AppCtx, event: Event)` or `async fn handler(event: Event)`";

pub(crate) fn expand_on(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let event = &capability.tokens;
    let private = &capability.private;
    let (ev, kind) = match parse_on_args(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let delivery = match kind {
        Delivery::EachProcess => quote!(#private::OnDelivery::EachProcess),
        Delivery::Once => quote!(#private::OnDelivery::Once),
        Delivery::Durable => quote!(#private::OnDelivery::Durable),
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
        return syn::Error::new_spanned(&input.sig.inputs, ON_SIGNATURE)
            .to_compile_error()
            .into();
    }
    if arguments == 2 {
        if let Some(FnArg::Typed(first)) = input.sig.inputs.first() {
            if !is_app_ctx(&first.ty) {
                return syn::Error::new_spanned(&first.ty, ON_SIGNATURE)
                    .to_compile_error()
                    .into();
            }
        }
    }
    let returns_unit = match &input.sig.output {
        syn::ReturnType::Default => true,
        syn::ReturnType::Type(_, output) => match &**output {
            syn::Type::Tuple(tuple) if tuple.elems.is_empty() => true,
            syn::Type::Path(path)
                if path
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "Result") =>
            {
                false
            }
            other => {
                return syn::Error::new_spanned(
                    other,
                    "#[on(Event)] handler must return `()` or `Result<(), E>`",
                )
                .to_compile_error()
                .into();
            }
        },
    };
    let fname = &input.sig.ident;
    let reg_fn = format_ident!("__kxed_on_{}", fname.unraw(), span = fname.span());
    let call = if arguments == 2 {
        quote!(#fname(__kxed_ctx, event).await)
    } else {
        quote!(#fname(event).await)
    };
    // durable 的 `Err` 要求 `E: CallFailure`，报错落在返回类型上；其余订阅只记录 `Display`。
    let failed = if kind == Delivery::Durable {
        quote_spanned! {input.sig.output.span()=>
            #private::EventOnOutcome::durable_failure(&error)
        }
    } else {
        quote! {
            #private::EventOnOutcome::Failed {
                message: ::std::string::ToString::to_string(&error),
                class: ::core::option::Option::None,
            }
        }
    };
    let outcome = if returns_unit {
        quote! {{ #call; #private::EventOnOutcome::Handled }}
    } else {
        quote! {
            match #call {
                ::core::result::Result::Ok(()) => #private::EventOnOutcome::Handled,
                ::core::result::Result::Err(error) => #failed,
            }
        }
    };
    let expanded = quote! {
        #input
        fn #reg_fn<'a>(bytes: #event::Bytes, __kxed_ctx: &'a #private::__AppCtx) -> #private::OnFut<'a> {
            Box::pin(async move {
                let _ = __kxed_ctx;
                match #private::postcard_from::<#ev>(&bytes) {
                    Some(event) => #outcome,
                    None => #private::EventOnOutcome::DecodeRejected,
                }
            })
        }
        #private::__inventory::submit! {
            #private::EventOn {
                identity: <#ev as #event::Event>::IDENTITY,
                version: <#ev as #event::Event>::VERSION,
                handler: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#fname)),
                delivery: #delivery,
                call: #reg_fn,
            }
        }
    };
    expanded.into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    EachProcess,
    Once,
    Durable,
}

const ON_EVENT_TYPE: &str = "#[on] takes the event type, for example #[on(Notice)]";

/// `#[on(Event)]`、`#[on(Event, once)]` 或 `#[on(Event, durable)]`；字符串字面量或缺参数时给出写法，而不是 syn 的 `expected identifier`。
fn parse_on_args(attr: TokenStream) -> syn::Result<(syn::Path, Delivery)> {
    let parser = |input: syn::parse::ParseStream| {
        let event: syn::Path = input
            .parse()
            .map_err(|error| syn::Error::new(error.span(), ON_EVENT_TYPE))?;
        let mut delivery = Delivery::EachProcess;
        while !input.is_empty() {
            input.parse::<syn::Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let argument = input.call(syn::Ident::parse_any)?;
            let requested = match argument.to_string().as_str() {
                "once" => Delivery::Once,
                "durable" => Delivery::Durable,
                _ => {
                    return Err(syn::Error::new(
                        argument.span(),
                        "unsupported #[on] argument; expected `once` or `durable`",
                    ))
                }
            };
            if input.peek(syn::Token![=]) {
                return Err(syn::Error::new(
                    argument.span(),
                    format!("#[on] {argument} takes no value; write {argument}"),
                ));
            }
            if delivery == requested {
                return Err(syn::Error::new(
                    argument.span(),
                    format!("duplicate #[on] argument `{argument}`"),
                ));
            }
            if delivery != Delivery::EachProcess {
                return Err(syn::Error::new(
                    argument.span(),
                    "`once` and `durable` are mutually exclusive",
                ));
            }
            delivery = requested;
        }
        Ok((event, delivery))
    };
    syn::parse::Parser::parse(parser, attr)
}
