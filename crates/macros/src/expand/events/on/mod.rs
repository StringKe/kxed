mod mode;

use crate::support::{event_path, is_app_ctx, is_context};
use mode::{parse_on_args, Delivery};
use proc_macro::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{parse_macro_input, FnArg, ItemFn, Type};

const ON_SIGNATURE: &str = "#[on(Notice)] handler takes an optional context and the event: `async fn handler(ctx: &AppCtx, event: Notice)` or `async fn handler(event: Notice)`; a durable subscriber may take `ctx: &TaskCtx` instead; the context type must end in `AppCtx` or `TaskCtx`, a type alias is not accepted";

/// 订阅函数的首参：没有、`&AppCtx`，或只给 durable 订阅的 `&TaskCtx`（写出的类型路径原样用于取回投递 Task 的上下文）。
enum Context {
    None,
    App,
    Task(Box<Type>),
}

pub(crate) fn expand_on(attr: TokenStream, item: TokenStream) -> TokenStream {
    let capability = match event_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let private = &capability.private;
    let args = match parse_on_args(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let input = parse_macro_input!(item as ItemFn);
    let context = match inspect(&input, args.delivery) {
        Ok(context) => context,
        Err(error) => return error.to_compile_error().into(),
    };
    let returns_unit = match returns_unit(&input.sig.output) {
        Ok(unit) => unit,
        Err(error) => return error.to_compile_error().into(),
    };
    let ev = &args.event;
    let delivery = match args.delivery {
        Delivery::EveryProcess => quote!(#private::OnDelivery::EveryProcess),
        Delivery::Once => quote!(#private::OnDelivery::Once),
        Delivery::Durable => quote!(#private::OnDelivery::Durable),
    };
    let fname = &input.sig.ident;
    let reg_fn = format_ident!("__kxed_on_{}", fname.unraw(), span = fname.span());
    let (prepare, call) = match &context {
        Context::None => (quote!(), quote!(#fname(event).await)),
        Context::App => (quote!(), quote!(#fname(__kxed_ctx, event).await)),
        Context::Task(task) => (
            quote! {
                let __kxed_task: &#task = __kxed_task
                    .and_then(|task| task.downcast_ref::<#task>())
                    .expect("durable subscribers run inside the delivery task");
            },
            quote!(#fname(__kxed_task, event).await),
        ),
    };
    // durable 的 `Err` 要求 `E: CallFailure`，报错落在返回类型上；其余订阅只记录 `Display`。
    let failed = if args.delivery == Delivery::Durable {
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
    let default = quote!(::core::stringify!(#fname));
    // durable 的持久身份缺省是函数名；其余订阅的名字只进日志，保留声明处路径。
    let handler = match &args.name {
        Some(name) => quote!(#name),
        None if args.delivery == Delivery::Durable => default.clone(),
        None => source.clone(),
    };
    let durable_name = (args.delivery == Delivery::Durable).then(|| {
        let explicit = args.name.is_some();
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
        fn #reg_fn<'a>(
            bytes: #private::Bytes,
            __kxed_ctx: &'a #private::__AppCtx,
            __kxed_task: ::core::option::Option<&'a (dyn ::core::any::Any + ::core::marker::Send + ::core::marker::Sync)>,
        ) -> #private::OnFut<'a> {
            ::std::boxed::Box::pin(async move {
                let _ = (__kxed_ctx, __kxed_task);
                match #private::decode_payload::<#ev>(&bytes) {
                    ::core::option::Option::Some(event) => {
                        #prepare
                        #outcome
                    }
                    ::core::option::Option::None => #private::EventOnOutcome::DecodeRejected,
                }
            })
        }
        #private::__inventory::submit! {
            #private::EventOn {
                event: <#ev as #private::Event>::NAME,
                handler: #handler,
                delivery: #delivery,
                call: #reg_fn,
            }
        }
        #durable_name
    };
    expanded.into()
}

fn inspect(input: &ItemFn, delivery: Delivery) -> syn::Result<Context> {
    if input.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            &input.sig,
            "#[on] requires an async function; write `async fn`",
        ));
    }
    let arguments = input.sig.inputs.len();
    if !(1..=2).contains(&arguments)
        || input
            .sig
            .inputs
            .iter()
            .any(|argument| !matches!(argument, FnArg::Typed(_)))
    {
        return Err(syn::Error::new_spanned(&input.sig.inputs, ON_SIGNATURE));
    }
    let Some(FnArg::Typed(first)) = input.sig.inputs.first() else {
        return Err(syn::Error::new_spanned(&input.sig.inputs, ON_SIGNATURE));
    };
    if arguments == 1 {
        if is_app_ctx(&first.ty) || is_context(&first.ty, "TaskCtx") {
            return Err(syn::Error::new_spanned(
                &first.ty,
                "#[on(Notice)] handler always receives the event after the context; add it as the second argument, written `_: Notice` when the handler does not read it",
            ));
        }
        return Ok(Context::None);
    }
    if is_app_ctx(&first.ty) {
        return Ok(Context::App);
    }
    if !is_context(&first.ty, "TaskCtx") {
        return Err(syn::Error::new_spanned(&first.ty, ON_SIGNATURE));
    }
    if delivery != Delivery::Durable {
        return Err(syn::Error::new_spanned(
            &first.ty,
            "#[on] only durable subscribers run inside a Task and receive `&TaskCtx`; add `durable` or take `ctx: &AppCtx`",
        ));
    }
    let Type::Reference(reference) = &*first.ty else {
        return Err(syn::Error::new_spanned(&first.ty, ON_SIGNATURE));
    };
    Ok(Context::Task(reference.elem.clone()))
}

fn returns_unit(output: &syn::ReturnType) -> syn::Result<bool> {
    match output {
        syn::ReturnType::Default => Ok(true),
        syn::ReturnType::Type(_, output) => match &**output {
            Type::Tuple(tuple) if tuple.elems.is_empty() => Ok(true),
            Type::Path(path)
                if path
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "Result") =>
            {
                Ok(false)
            }
            other => Err(syn::Error::new_spanned(
                other,
                "#[on(Notice)] handler must return `()` or `Result<(), E>`",
            )),
        },
    }
}
