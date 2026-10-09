use crate::support::postcard::{reject_postcard_incompatible, reject_self_describing};
use crate::support::shape::{fingerprint, struct_body, type_text};
use crate::support::wire::{declaration_source, default_identity};
use crate::support::{add_serde_derives, task_path};
use args::{apply_defaults, parse_arguments, validate_arguments, Arguments, Mode};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{parse_macro_input, ItemStruct};

mod args;

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let task = match task_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let mut input = parse_macro_input!(item as ItemStruct);
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return syn::Error::new_spanned(
            &input.generics,
            "#[task] requires a non-generic struct declaration; move the type parameter into a concrete field type",
        )
        .to_compile_error()
        .into();
    }
    let mut arguments = match parse_arguments(attr) {
        Ok(arguments) => arguments,
        Err(error) => return error.to_compile_error().into(),
    };
    apply_defaults(&mut arguments);
    if let Err(error) = validate_arguments(&arguments) {
        return error.to_compile_error().into();
    }
    if let Err(error) = reject_postcard_incompatible(&input, "task") {
        return error.to_compile_error().into();
    }
    for ty in [&arguments.output, &arguments.error].into_iter().flatten() {
        if let Err(error) = reject_self_describing(ty, "#[task] output and error types") {
            return error.to_compile_error().into();
        }
    }
    let shape = shape(&input, &arguments);
    input = add_serde_derives(input, &task);
    render(input, arguments, &task.private, shape).into()
}

/// 只有决定 wire 形状的参数进入指纹；死信、队列、优先级与重试是执行策略，改动它们不改变已持久化记录的解码。
fn shape(input: &ItemStruct, arguments: &Arguments) -> u64 {
    let mut body = struct_body(input);
    let error = match &arguments.error {
        Some(error) => type_text(Some(error)),
        None => "AppErr".to_owned(),
    };
    body.push_str(&format!(
        "mode={};output={};error={error};child={};",
        arguments.mode.map_or("-", Mode::name),
        type_text(arguments.output.as_ref()),
        type_text(arguments.child.as_ref()),
    ));
    fingerprint("task", &body)
}

fn render(
    input: ItemStruct,
    arguments: Arguments,
    private: &proc_macro2::TokenStream,
    shape: u64,
) -> proc_macro2::TokenStream {
    let name = &input.ident;
    let error = arguments
        .error
        .map_or_else(|| quote!(#private::__AppErr), |error| quote!(#error));
    let max_input = arguments.max_input.map_or_else(
        || quote!(#private::DEFAULT_TASK_INPUT_BYTES),
        |bytes| quote!(#bytes),
    );
    let max_result = arguments.max_result.map_or_else(
        || quote!(#private::DEFAULT_TASK_RESULT_BYTES),
        |bytes| quote!(#bytes),
    );
    let version = arguments.version.unwrap_or(1);
    let identity = default_identity(arguments.identity.as_ref(), name);
    let explicit = arguments.identity.is_some();
    let source = declaration_source(name);
    let aliases = arguments.aliases.unwrap_or_default();
    let dead_letter = arguments.dead_letter.map(|()| {
        quote!(
            const DEAD_LETTER: bool = true;
        )
    });
    let priority = arguments.priority.map(|priority| {
        let variant = syn::Ident::new(priority.variant(), proc_macro2::Span::call_site());
        quote!(const PRIORITY: #private::TaskPriority = #private::TaskPriority::#variant;)
    });
    let queue = arguments
        .queue
        .as_ref()
        .map(|queue| quote!(const QUEUE: &'static str = #queue;));
    let retry = arguments.retry.map(|retry| {
        let constructor = syn::Ident::new(retry.constructor(), proc_macro2::Span::call_site());
        quote!(const RETRY: #private::RetryPolicy = #private::RetryPolicy::#constructor();)
    });
    let declared_mode = arguments.mode.expect("validated mode");
    let retried_error = match (declared_mode, &arguments.child) {
        (Mode::Map | Mode::MapReduce, Some(child)) => {
            quote_spanned!(child.span()=> <#child as #private::TaskSpec>::Error)
        }
        _ => error.clone(),
    };
    let classified = matches!(arguments.retry, Some(args::Retry::AtLeastOnce))
        .then(|| classified_error(private, &retried_error))
        .unwrap_or_default();
    let call_failure = call_failure_probe(private, &error);
    let (mode, output, register) = match declared_mode {
        Mode::Normal => {
            let output = arguments.output.expect("validated output");
            (
                quote!(#private::TaskMode::Normal),
                quote!(#output),
                quote!(service.register_normal::<#name>()),
            )
        }
        Mode::Map => (
            quote!(#private::TaskMode::Map),
            quote!(#private::MapReport),
            quote!(service.register_map::<#name>()),
        ),
        Mode::MapReduce => {
            let output = arguments.output.expect("validated output");
            (
                quote!(#private::TaskMode::MapReduce),
                quote!(#output),
                quote!(service.register_map_reduce::<#name>()),
            )
        }
    };
    let child_assertion = match (declared_mode, arguments.child) {
        (Mode::Map, Some(child)) => quote! {
            const _: fn() = || {
                fn assert_child<T: #private::MapTask<Child = #child>>() {}
                assert_child::<#name>();
            };
        },
        (Mode::MapReduce, Some(child)) => quote! {
            const _: fn() = || {
                fn assert_child<T: #private::MapReduceTask<Child = #child>>() {}
                assert_child::<#name>();
            };
        },
        _ => quote! {},
    };
    quote! {
        #input

        impl #private::TaskSpec for #name {
            type Output = #output;
            type Error = #error;
            const KEY: u64 = #private::key_of(#identity);
            const IDENTITY: &'static str = #identity;
            const ALIASES: &'static [&'static str] = &[#(#aliases),*];
            const VERSION: u32 = #version;
            const MODE: #private::TaskMode = #mode;
            const MAX_ENCODED_INPUT_BYTES: usize = #max_input;
            const MAX_ENCODED_RESULT_BYTES: usize = #max_result;
            #dead_letter
            #priority
            #queue
            #retry
            #call_failure
        }

        impl #name {
            #[doc(hidden)]
            pub const __KXED_TASK_SHAPE: u64 = #shape;
        }

        #child_assertion
        #classified

        #private::__inventory::submit! {
            #private::TaskDeclaration {
                key: <#name as #private::TaskSpec>::KEY,
                identity: <#name as #private::TaskSpec>::IDENTITY,
                explicit: #explicit,
                aliases: <#name as #private::TaskSpec>::ALIASES,
                source: #source,
                version: <#name as #private::TaskSpec>::VERSION,
                mode: <#name as #private::TaskSpec>::MODE,
                register: |service| #register,
            }
        }

        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Task,
                identity: <#name as #private::TaskSpec>::IDENTITY,
                version: <#name as #private::TaskSpec>::VERSION,
                shape: #name::__KXED_TASK_SHAPE,
            }
        }
    }
}

/// 声明级 `retry` 与 durable 订阅同一要求：错误类型没有失败分类时，确定性错误也会被重试，所以在编译期拒绝。
/// Map 与 MapReduce 根只跑一次，被重试的是 child，检查的是 child 的错误类型。
fn classified_error(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    quote_spanned! {error.span()=>
        const _: fn() = || {
            fn retried_error_must_implement_call_failure<E: #private::CallFailure>() {}
            retried_error_must_implement_call_failure::<#error>();
        };
    }
}

/// 稳定版没有 specialization：错误类型是展开处的具体类型，autoref 选中 `CallFailure` 实现，没有实现时退到 `None`。
fn call_failure_probe(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    quote! {
        fn call_failure(
            error: &#error,
        ) -> ::core::option::Option<&(dyn #private::CallFailure + 'static)> {
            struct __KxedProbe<'a, E>(&'a E);
            trait __KxedClassified<'a> {
                fn __kxed_failure(&self) -> ::core::option::Option<&'a (dyn #private::CallFailure + 'static)>;
            }
            impl<'a, E: #private::CallFailure + 'static> __KxedClassified<'a> for &__KxedProbe<'a, E> {
                fn __kxed_failure(&self) -> ::core::option::Option<&'a (dyn #private::CallFailure + 'static)> {
                    ::core::option::Option::Some(self.0)
                }
            }
            trait __KxedUnclassified<'a> {
                fn __kxed_failure(&self) -> ::core::option::Option<&'a (dyn #private::CallFailure + 'static)>;
            }
            impl<'a, E> __KxedUnclassified<'a> for __KxedProbe<'a, E> {
                fn __kxed_failure(&self) -> ::core::option::Option<&'a (dyn #private::CallFailure + 'static)> {
                    ::core::option::Option::None
                }
            }
            (&&__KxedProbe(error)).__kxed_failure()
        }
    }
}
