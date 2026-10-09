use crate::support::wire::validate_wire_name;
use crate::support::{event_path, is_app_ctx};
use proc_macro::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned;
use syn::{parse_macro_input, Expr, ExprArray, FnArg, ItemFn, Lit, LitStr};

const ON_SIGNATURE: &str = "#[on(Notice)] handler takes an optional `&AppCtx` and the event: `async fn handler(ctx: &AppCtx, event: Notice)` or `async fn handler(event: Notice)`; the context type must end in `AppCtx`, a type alias is not accepted";

pub(crate) fn expand_on(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let event = &capability.tokens;
    let private = &capability.private;
    let args = match parse_on_args(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let ev = &args.event;
    let kind = args.delivery;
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
                    "#[on(Notice)] handler must return `()` or `Result<(), E>`",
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
    let source = quote!(::core::concat!(
        ::core::module_path!(),
        "::",
        ::core::stringify!(#fname)
    ));
    let default = quote!(::core::concat!(
        ::core::env!("CARGO_CRATE_NAME"),
        "::",
        ::core::stringify!(#fname)
    ));
    // durable 缺省持久身份与 `#[task]` 同口径，搬 module 不变；旧版本按声明处路径、补 `identity` 之前按缺省身份写下的记录经 `source` 与 `default` 接回。其余订阅的名字只进日志，保留声明处路径。
    let handler = match &args.identity {
        Some(identity) => quote!(#identity),
        None if kind == Delivery::Durable => default.clone(),
        None => source.clone(),
    };
    let durable_name = (kind == Delivery::Durable).then(|| {
        let explicit = args.identity.is_some();
        let aliases = &args.aliases;
        quote! {
            #private::__inventory::submit! {
                #private::DurableOnName {
                    handler: #handler,
                    source: #source,
                    default: #default,
                    explicit: #explicit,
                    aliases: &[#(#aliases),*],
                }
            }
        }
    });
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
                handler: #handler,
                delivery: #delivery,
                call: #reg_fn,
            }
        }
        #durable_name
    };
    expanded.into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    EachProcess,
    Once,
    Durable,
}

struct OnArgs {
    event: syn::Path,
    delivery: Delivery,
    identity: Option<LitStr>,
    aliases: Vec<LitStr>,
}

const ON_EVENT_TYPE: &str = "#[on] takes the event type, for example #[on(Notice)]";
const ON_ARGUMENTS: &str =
    "unsupported #[on] argument; expected `once`, `durable`, `identity = \"..\"` or `aliases = [\"..\"]`";
const ON_ALIASES: &str =
    "#[on] aliases must be string literals; write aliases = [\"app::orders::on_paid\"]";

/// `#[on(E)]`、`#[on(E, once)]` 或 `#[on(E, durable, identity = "..", aliases = [".."])]`；
/// 字符串字面量或缺参数时给出写法，而不是 syn 的 `expected identifier`。
fn parse_on_args(attr: TokenStream) -> syn::Result<OnArgs> {
    let parser = |input: ParseStream| {
        let event: syn::Path = input
            .parse()
            .map_err(|error| syn::Error::new(error.span(), ON_EVENT_TYPE))?;
        let mut args = OnArgs {
            event,
            delivery: Delivery::EachProcess,
            identity: None,
            aliases: Vec::new(),
        };
        let mut named: Option<proc_macro2::Span> = None;
        let mut aliased = false;
        while !input.is_empty() {
            input.parse::<syn::Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let argument = input.call(syn::Ident::parse_any)?;
            match argument.to_string().as_str() {
                "identity" => {
                    let literal = valued(input, &argument)?.parse::<LitStr>()?;
                    validate_wire_name("on", "identity", &literal)?;
                    if args.identity.replace(literal).is_some() {
                        return Err(duplicate(&argument, "identity = .."));
                    }
                    named = named.or(Some(argument.span()));
                }
                "aliases" => {
                    let array = valued(input, &argument)?.parse::<ExprArray>()?;
                    if std::mem::replace(&mut aliased, true) {
                        return Err(duplicate(&argument, "aliases = [..]"));
                    }
                    args.aliases = aliases(&array)?;
                    named = named.or(Some(argument.span()));
                }
                "once" | "durable" => {
                    let requested = if argument == "once" {
                        Delivery::Once
                    } else {
                        Delivery::Durable
                    };
                    if input.peek(syn::Token![=]) {
                        return Err(syn::Error::new(
                            argument.span(),
                            format!("#[on] {argument} takes no value; write {argument}"),
                        ));
                    }
                    if args.delivery == requested {
                        return Err(duplicate(&argument, &argument.to_string()));
                    }
                    if args.delivery != Delivery::EachProcess {
                        return Err(syn::Error::new(
                            argument.span(),
                            "#[on] `once` and `durable` are mutually exclusive; keep `once` for delivery in the emitting process only, or `durable` for at-least-once delivery through emit_durable",
                        ));
                    }
                    args.delivery = requested;
                }
                _ => return Err(syn::Error::new(argument.span(), ON_ARGUMENTS)),
            }
        }
        if let Some(span) = named.filter(|_| args.delivery != Delivery::Durable) {
            return Err(syn::Error::new(
                span,
                "#[on] identity and aliases name a durable subscriber; add `durable` or remove them",
            ));
        }
        Ok(args)
    };
    syn::parse::Parser::parse(parser, attr)
}

fn valued<'a>(input: ParseStream<'a>, argument: &syn::Ident) -> syn::Result<ParseStream<'a>> {
    if !input.peek(syn::Token![=]) {
        return Err(syn::Error::new(
            argument.span(),
            format!("#[on] {argument} takes a value; write {argument} = .."),
        ));
    }
    input.parse::<syn::Token![=]>()?;
    Ok(input)
}

fn duplicate(argument: &syn::Ident, keep: &str) -> syn::Error {
    syn::Error::new(
        argument.span(),
        format!("duplicate #[on] argument `{argument}`; keep a single `{keep}`"),
    )
}

fn aliases(array: &ExprArray) -> syn::Result<Vec<LitStr>> {
    array
        .elems
        .iter()
        .map(|element| match element {
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(alias) => {
                    validate_wire_name("on", "aliases", alias)?;
                    Ok(alias.clone())
                }
                other => Err(syn::Error::new_spanned(other, ON_ALIASES)),
            },
            other => Err(syn::Error::new_spanned(other, ON_ALIASES)),
        })
        .collect()
}
