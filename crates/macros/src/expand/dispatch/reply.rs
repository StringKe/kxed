use proc_macro2::TokenStream;
use quote::quote_spanned;
use syn::spanned::Spanned;
use syn::Type;

/// 守卫是结构体字段类型的泛型约束，在 wfcheck 阶段失败，是返回类型不能跨进程时唯一的一条报错。
/// 约束与 facade `__private::ReplyChecked` 的选路约束一致：守卫报错时选路恰好落到不触及 serde 约束的一侧。
pub(super) fn reply_guard(private: &TokenStream, ty: &Type) -> TokenStream {
    quote_spanned! {ty.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a #[dispatch] return type: the reply crosses processes, so the value and the error must be Serialize + Deserialize",
                label = "write `Result<T, AppErr>` here, or derive Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; a #[dispatch] function returns `Result<T, AppErr>` or its own error type with `#[derive(Serialize, Deserialize)]`"
            )]
            trait DispatchReplyCrossesProcesses {}
            #[diagnostic::do_not_recommend]
            impl<T, E> DispatchReplyCrossesProcesses for ::core::result::Result<T, E>
            where
                T: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
                E: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
            {}
            #[allow(dead_code)]
            struct DispatchReplyMustCrossProcesses<R: DispatchReplyCrossesProcesses>(R);
            #[allow(dead_code)]
            struct __KxedDispatchReplyGuard(DispatchReplyMustCrossProcesses<#ty>);
        };
    }
}
