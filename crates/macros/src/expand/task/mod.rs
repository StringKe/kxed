mod args;
mod limits;
mod signature;
#[cfg(test)]
mod tests;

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
    let serializable = serializable_error(&task.private, &error_type(&shape, &task.private));
    let rendered = render(&shape, arguments, &task.private, fingerprint);
    quote!(#serializable #input #rendered).into()
}

/// 写了 `Result<O, E>` 时是 `E`，单参数别名经 `__TaskResult` 取别名里的错误类型。
fn error_type(shape: &TaskImpl, private: &proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    let result = &shape.result;
    shape.error.as_ref().map_or_else(
        || quote_spanned!(result.span()=> <#result as #private::__TaskResult>::Error),
        |error| quote!(#error),
    )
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
    let error = error_type(shape, private);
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
    let encrypted = arguments.encrypted.map(|()| {
        quote!(
            const ENCRYPTED: bool = true;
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
    let exclusive = arguments.exclusive.as_ref().map(|template| {
        let method = key_method(template, quote!(exclusive_key));
        quote!(const EXCLUSIVE: bool = true; #method)
    });
    let exclusive_policy = arguments.exclusive_policy.map(|mode| {
        let variant = syn::Ident::new(mode.variant(), proc_macro2::Span::call_site());
        quote!(const EXCLUSIVE_POLICY: #private::ExclusivePolicy = #private::ExclusivePolicy::#variant;)
    });
    let unique = arguments.unique.as_ref().map(|template| {
        let method = key_method(template, quote!(unique_key));
        quote!(const UNIQUE: bool = true; #method)
    });
    let unique_policy = arguments.unique_until.map(|until| {
        let variant = syn::Ident::new(until.variant(), proc_macro2::Span::call_site());
        quote!(const UNIQUE_POLICY: #private::UniquePolicy = #private::UniquePolicy::#variant;)
    });
    let rate = arguments.rate.as_ref().map(|args::Rate { limit, window_ms }| {
        quote!(const RATE: ::core::option::Option<#private::TaskRate> = ::core::option::Option::Some(#private::TaskRate::new(#limit, ::core::time::Duration::from_millis(#window_ms)));)
    });
    let global_concurrency = arguments.global_concurrency.map(|slots| {
        quote!(const GLOBAL_CONCURRENCY: ::core::option::Option<u32> = ::core::option::Option::Some(#slots);)
    });
    let slow = arguments.slow_ms.map(|millis| {
        quote!(const SLOW_THRESHOLD: ::core::option::Option<::core::time::Duration> = ::core::option::Option::Some(::core::time::Duration::from_millis(#millis));)
    });
    let failed_hook = shape.failed_hook.then(|| {
        quote!(
            const FAILED_HOOK: bool = true;
        )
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
        impl #private::TaskSpec for #self_ty {
            type Output = #output;
            type Error = #error;
            const KEY: u64 = #private::key_of(#identity);
            const NAME: &'static str = #identity;
            const ALIASES: &'static [&'static str] = &[#(#aliases),*];
            const VERSION: u32 = 1;
            const MODE: #private::TaskMode = #mode;
            const MAX_ENCODED_INPUT_BYTES: usize = #max_input;
            const MAX_ENCODED_RESULT_BYTES: usize = #max_result;
            #dead_letter
            #encrypted
            #priority
            #queue
            #retry
            #exclusive
            #exclusive_policy
            #unique
            #unique_policy
            #rate
            #global_concurrency
            #slow
            #failed_hook
            #call_failure
        }

        impl #self_ty {
            #[doc(hidden)]
            pub const __KXED_TASK_SHAPE: u64 = #fingerprint;
        }

        #classified

        #private::__inventory::submit! {
            #private::TaskRegistration {
                key: <#self_ty as #private::TaskSpec>::KEY,
                name: <#self_ty as #private::TaskSpec>::NAME,
                explicit: #explicit,
                aliases: <#self_ty as #private::TaskSpec>::ALIASES,
                source: #source,
                version: <#self_ty as #private::TaskSpec>::VERSION,
                mode: <#self_ty as #private::TaskSpec>::MODE,
                queue: <#self_ty as #private::TaskSpec>::QUEUE,
                retry: <#self_ty as #private::TaskSpec>::RETRY,
                dead_letter: <#self_ty as #private::TaskSpec>::DEAD_LETTER,
                encrypted: <#self_ty as #private::TaskSpec>::ENCRYPTED,
                register: |service| #register,
                storage_refusal: <#self_ty as #private::TaskSpec>::storage_refusal,
            }
        }

        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Task,
                identity: <#self_ty as #private::TaskSpec>::NAME,
                version: <#self_ty as #private::TaskSpec>::VERSION,
                shape: <#self_ty>::__KXED_TASK_SHAPE,
            }
        }
    }
}

/// 引用了字段的模板交给 `format!`，字段以具名参数显式传入，不依赖隐式捕获的卫生规则；没有引用字段时键是常量。
fn key_method(
    exclusive: &args::Exclusive,
    method: proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let args::Exclusive {
        template,
        fields,
        key,
    } = exclusive;
    let value = if fields.is_empty() {
        quote!(::std::string::String::from(#key))
    } else {
        quote!({
            let Self { #(#fields,)* .. } = self;
            ::std::format!(#template, #(#fields = #fields),*)
        })
    };
    quote! {
        fn #method(&self) -> ::core::option::Option<::std::string::String> {
            ::core::option::Option::Some(#value)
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

/// 守卫是结构体字段类型的泛型约束，在 wfcheck 阶段失败，排在 `TaskSpec::Error` 的 serde 约束报错之前；
/// 写成关联类型投影时 rustc 会下钻到 serde 约束，丢掉 `on_unimplemented`。
fn serializable_error(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    quote_spanned! {error.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a Task error: Task errors are stored with the task record and must be Serialize + Deserialize",
                label = "write `Result<O, AppErr>` here, or derive Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; a Task returns `Result<O, AppErr>` or its own error type with `#[derive(Serialize, Deserialize)]`; the following 2 E0277 errors about `Deserialize<'de>` and `Serialize` have the same cause"
            )]
            trait TaskErrorIsSerializable {}
            #[diagnostic::do_not_recommend]
            impl<E> TaskErrorIsSerializable for E
            where
                E: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
            {
            }
            #[allow(dead_code)]
            struct TaskErrorMustBeSerializable<E: TaskErrorIsSerializable>(E);
            #[allow(dead_code)]
            struct __KxedTaskErrorGuard(TaskErrorMustBeSerializable<#error>);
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
