use quote::{quote, quote_spanned};
use syn::spanned::Spanned;

/// 声明级 `retry` 与 durable 订阅同一要求：错误类型没有失败分类时，确定性错误也会被重试，所以在编译期拒绝。
/// Map 与 MapReduce 根只跑一次，被重试的是 child，检查的是 child 的错误类型；守卫名会出现在 E0277 里。
pub(super) fn classified_error(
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
pub(super) fn serializable_error(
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
pub(super) fn call_failure_probe(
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
