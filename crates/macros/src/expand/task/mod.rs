mod args;
mod signature;

use crate::support::shape::{fingerprint, type_text};
use crate::support::task_path;
use crate::support::wire::{declaration_source, default_name};
use args::{parse_arguments, validate_arguments, Arguments};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use signature::{inspect, Mode, TaskImpl};
use syn::spanned::Spanned;
use syn::{parse_macro_input, Item};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let task = match task_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input = match parse_macro_input!(item as Item) {
        Item::Impl(input) => input,
        Item::Struct(input) => {
            return syn::Error::new_spanned(
                &input.ident,
                "#[task] moved to the impl block: derive Serialize and Deserialize on the struct and write #[task] on `impl NormalTask for T`",
            )
            .to_compile_error()
            .into()
        }
        other => {
            return syn::Error::new_spanned(other, "#[task] goes on `impl NormalTask for T`, `impl MapTask for T` or `impl MapReduceTask for T`")
                .to_compile_error()
                .into()
        }
    };
    let arguments = match parse_arguments(attr) {
        Ok(arguments) => arguments,
        Err(error) => return error.to_compile_error().into(),
    };
    let shape = match inspect(&input) {
        Ok(shape) => shape,
        Err(error) => return error.to_compile_error().into(),
    };
    if let Err(error) = validate_arguments(&arguments, shape.mode) {
        return error.to_compile_error().into();
    }
    let fingerprint = fingerprint_of(&shape);
    let rendered = render(&shape, arguments, &task.private, fingerprint);
    quote!(#input #rendered).into()
}

/// 只有决定 wire 形状的项进入指纹，且只作诊断；死信、队列、优先级与重试是执行策略。
fn fingerprint_of(shape: &TaskImpl) -> u64 {
    let error = match &shape.error {
        Some(error) => type_text(Some(error)),
        None => format!("<{}>::Error", type_text(Some(&shape.result))),
    };
    fingerprint(
        "task",
        &format!(
            "mode={};output={};error={error};child={};",
            shape.mode.name(),
            type_text(shape.output.as_ref()),
            type_text(shape.child.as_ref()),
        ),
    )
}

fn render(
    shape: &TaskImpl,
    arguments: Arguments,
    private: &proc_macro2::TokenStream,
    fingerprint: u64,
) -> proc_macro2::TokenStream {
    let self_ty = &shape.self_ty;
    let result = &shape.result;
    let error = shape.error.as_ref().map_or_else(
        || quote_spanned!(result.span()=> <#result as #private::__TaskResult>::Error),
        |error| quote!(#error),
    );
    let max_input = arguments.max_input.map_or_else(
        || quote!(#private::DEFAULT_TASK_INPUT_BYTES),
        |bytes| quote!(#bytes),
    );
    let max_result = arguments.max_result.map_or_else(
        || quote!(#private::DEFAULT_TASK_RESULT_BYTES),
        |bytes| quote!(#bytes),
    );
    let identity = default_name(arguments.name.as_ref(), &shape.ident);
    let explicit = arguments.name.is_some();
    let source = declaration_source(&shape.ident);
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
    let (retried_error, guard) = match &shape.child {
        Some(child) => (
            quote_spanned!(child.span()=> <#child as #private::TaskSpec>::Error),
            syn::Ident::new("RetryNeedsChildCallFailure", child.span()),
        ),
        None => (
            error.clone(),
            syn::Ident::new("RetryNeedsCallFailure", error.span()),
        ),
    };
    let classified = matches!(arguments.retry, Some(args::Retry::AtLeastOnce))
        .then(|| classified_error(private, &retried_error, &guard))
        .unwrap_or_default();
    let serializable = serializable_error(private, &error);
    let call_failure = call_failure_probe(private, &error);
    let (mode, output, register) = match (shape.mode, &shape.output) {
        (Mode::Map, _) | (_, None) => (
            quote!(#private::TaskMode::Map),
            quote!(#private::MapReport),
            quote!(service.register_map::<#self_ty>()),
        ),
        (Mode::Normal, Some(output)) => (
            quote!(#private::TaskMode::Normal),
            quote!(#output),
            quote!(service.register_normal::<#self_ty>()),
        ),
        (Mode::MapReduce, Some(output)) => (
            quote!(#private::TaskMode::MapReduce),
            quote!(#output),
            quote!(service.register_map_reduce::<#self_ty>()),
        ),
    };
    quote! {
        #serializable

        impl #private::TaskSpec for #self_ty {
            type Output = #output;
            type Error = #error;
            const KEY: u64 = #private::key_of(#identity);
            const IDENTITY: &'static str = #identity;
            const ALIASES: &'static [&'static str] = &[#(#aliases),*];
            const VERSION: u32 = 1;
            const MODE: #private::TaskMode = #mode;
            const MAX_ENCODED_INPUT_BYTES: usize = #max_input;
            const MAX_ENCODED_RESULT_BYTES: usize = #max_result;
            #dead_letter
            #priority
            #queue
            #retry
            #call_failure
        }

        impl #self_ty {
            #[doc(hidden)]
            pub const __KXED_TASK_SHAPE: u64 = #fingerprint;
        }

        #classified

        #private::__inventory::submit! {
            #private::TaskDeclaration {
                key: <#self_ty as #private::TaskSpec>::KEY,
                identity: <#self_ty as #private::TaskSpec>::IDENTITY,
                explicit: #explicit,
                aliases: <#self_ty as #private::TaskSpec>::ALIASES,
                source: #source,
                version: <#self_ty as #private::TaskSpec>::VERSION,
                mode: <#self_ty as #private::TaskSpec>::MODE,
                queue: <#self_ty as #private::TaskSpec>::QUEUE,
                register: |service| #register,
            }
        }

        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Task,
                identity: <#self_ty as #private::TaskSpec>::IDENTITY,
                version: <#self_ty as #private::TaskSpec>::VERSION,
                shape: <#self_ty>::__KXED_TASK_SHAPE,
            }
        }
    }
}

/// 声明级 `retry` 与 durable 订阅同一要求：错误类型没有失败分类时，确定性错误也会被重试，所以在编译期拒绝。
/// Map 与 MapReduce 根只跑一次，被重试的是 child，检查的是 child 的错误类型；守卫名会出现在 E0277 里。
fn classified_error(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
    guard: &syn::Ident,
) -> proc_macro2::TokenStream {
    quote_spanned! {error.span()=>
        const _: fn() = || {
            #[allow(dead_code)]
            struct #guard<E: #private::CallFailure>(E);
            let _: ::core::option::Option<#guard<#error>> = ::core::option::Option::None;
        };
    }
}

/// 固有方法优先于 trait 方法：错误类型正是 `kxed::Result` 的 `Box<dyn Error + Send + Sync>` 时选中固有 `kind`，
/// 返回的标记类型不满足 `__TaskErrorAccepted`，报错带改法；其他类型走 trait 默认实现，不产生约束。
fn serializable_error(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    quote_spanned! {error.span()=>
        #[allow(dead_code)]
        const _: fn() = || {
            struct __KxedErrorProbe<E: ?::core::marker::Sized>(::core::marker::PhantomData<E>);
            impl __KxedErrorProbe<::std::boxed::Box<dyn ::std::error::Error + ::core::marker::Send + ::core::marker::Sync>> {
                fn kind(&self) -> #private::__KxedResultInTask {
                    #private::__KxedResultInTask
                }
            }
            trait __KxedErrorFallback {
                fn kind(&self) -> #private::__TaskErrorChecked {
                    #private::__TaskErrorChecked
                }
            }
            impl<E: ?::core::marker::Sized> __KxedErrorFallback for __KxedErrorProbe<E> {}
            fn accepted<T: #private::__TaskErrorAccepted>(_: T) {}
            accepted(__KxedErrorProbe::<#error>(::core::marker::PhantomData).kind());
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
