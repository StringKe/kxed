mod mode;

use crate::support::context::{context_mistake, rendered, ContextMistake};
use crate::support::{event_path, is_app_ctx, is_context};
use mode::{parse_on_args, Delivery};
use proc_macro::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{parse_macro_input, FnArg, ItemFn, Type};

const CONTEXTS: &[&str] = &["AppCtx", "TaskCtx"];
const ALIAS: &str = "the type path must end in `AppCtx` or `TaskCtx`, a type alias is not accepted";

/// 报错里的事件类型取 `#[on(..)]` 实际写的路径，用户照抄就能编译。
fn signature(event: &str) -> String {
    format!("#[on({event})] handler takes an optional context and the event: `async fn handler(ctx: &AppCtx, event: {event})` or `async fn handler(event: {event})`; a durable subscriber may take `ctx: &TaskCtx` instead")
}

/// 两个参数时首参不是 `&AppCtx` 或 `&TaskCtx`：按值、`&mut`、别名与其他写法各给一条改法，与 `#[dispatch]` 一致。
fn wrong_context(ty: &Type, event: &str, event_name: &str) -> String {
    let advice = match context_mistake(ty, CONTEXTS, &[event_name]) {
        ContextMistake::NamesContext(name) => {
            format!("take the context by shared reference: write `ctx: &{name}`")
        }
        ContextMistake::Alias => ALIAS.to_owned(),
        ContextMistake::Other => format!(
            "the context comes first: write `async fn handler(ctx: &AppCtx, event: {event})`, or `async fn handler(event: {event})` without a context"
        ),
    };
    format!(
        "#[on({event})] first parameter must be `&AppCtx`, or `&TaskCtx` in a durable subscriber, found `{}`; {advice}",
        rendered(ty)
    )
}

/// 只有一个参数却是上下文（不论按值、`&mut` 还是共享引用）：事件不能省。
fn context_only(event: &str) -> String {
    format!("#[on({event})] handler always receives the event after the context; write `async fn handler(ctx: &AppCtx, event: {event})`, or `_: {event}` when the handler does not read the event")
}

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
    let context = match inspect(&input, &args.event, args.delivery) {
        Ok(context) => context,
        Err(error) => return error.to_compile_error().into(),
    };
    let returns_unit = match returns_unit(&input.sig.output, &rendered(&args.event)) {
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
        ) -> #private::OnFuture<'a> {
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

fn inspect(input: &ItemFn, event: &syn::Path, delivery: Delivery) -> syn::Result<Context> {
    if input.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            &input.sig,
            "#[on] requires an async function; write `async fn`",
        ));
    }
    let event_name = event
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default();
    let event = rendered(event);
    let arguments = input.sig.inputs.len();
    if !(1..=2).contains(&arguments)
        || input
            .sig
            .inputs
            .iter()
            .any(|argument| !matches!(argument, FnArg::Typed(_)))
    {
        return Err(syn::Error::new_spanned(
            &input.sig.inputs,
            signature(&event),
        ));
    }
    let Some(FnArg::Typed(first)) = input.sig.inputs.first() else {
        return Err(syn::Error::new_spanned(
            &input.sig.inputs,
            signature(&event),
        ));
    };
    if arguments == 1 {
        let named_context = matches!(
            context_mistake(&first.ty, CONTEXTS, &[]),
            ContextMistake::NamesContext(_)
        );
        if named_context {
            return Err(syn::Error::new_spanned(&first.ty, context_only(&event)));
        }
        return Ok(Context::None);
    }
    if is_app_ctx(&first.ty) {
        return Ok(Context::App);
    }
    if !is_context(&first.ty, "TaskCtx") {
        let message = wrong_context(&first.ty, &event, &event_name);
        return Err(syn::Error::new_spanned(&first.ty, message));
    }
    if delivery != Delivery::Durable {
        return Err(syn::Error::new_spanned(
            &first.ty,
            "#[on] only durable subscribers run inside a Task and receive `&TaskCtx`; add `durable` or take `ctx: &AppCtx`",
        ));
    }
    let Type::Reference(reference) = &*first.ty else {
        return Err(syn::Error::new_spanned(&first.ty, signature(&event)));
    };
    Ok(Context::Task(reference.elem.clone()))
}

fn returns_unit(output: &syn::ReturnType, event: &str) -> syn::Result<bool> {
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
                format!("#[on({event})] handler must return `()` or `Result<(), E>`"),
            )),
        },
    }
}
