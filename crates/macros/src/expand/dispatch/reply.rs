use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Ident, Type};

/// 守卫与选路共用这一组约束，两者结论一致：守卫报错时选路恰好落到不触及 serde 约束的一侧。
fn wire_bounds(private: &TokenStream) -> TokenStream {
    quote! {
        T: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
        E: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
    }
}

/// 守卫是结构体字段类型的泛型约束，在 wfcheck 阶段失败，是返回类型不能跨进程时唯一的一条报错。
pub(super) fn reply_guard(private: &TokenStream, ty: &Type) -> TokenStream {
    let bounds = wire_bounds(private);
    quote_spanned! {ty.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a #[dispatch] return type: the reply crosses processes, so the value and the error must be Serialize + Deserialize",
                label = "write `Result<T, AppErr>` here, or derive Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; a #[dispatch] function returns `Result<T, AppErr>` or its own error type with `#[derive(Serialize, Deserialize)]`"
            )]
            trait DispatchReplyCrossesProcesses {}
            #[diagnostic::do_not_recommend]
            impl<T, E> DispatchReplyCrossesProcesses for ::core::result::Result<T, E> where #bounds {}
            #[allow(dead_code)]
            struct DispatchReplyMustCrossProcesses<R: DispatchReplyCrossesProcesses>(R);
            #[allow(dead_code)]
            struct __KxedDispatchReplyGuard(DispatchReplyMustCrossProcesses<#ty>);
        };
    }
}

/// 按返回类型在展开处选路（autoref 特化）：满足约束时 `Wire` 原样传值；不满足时守卫已报错，
/// `Rejected` 把应答换成能编码的占位类型，函数体里的 serde 约束不再对同一原因连报。
pub(super) fn reply_paths(private: &TokenStream, module: &Ident) -> TokenStream {
    let bounds = wire_bounds(private);
    quote! {
        #[doc(hidden)]
        #[allow(dead_code)]
        mod #module {
            pub(super) struct Probe<R>(pub(super) ::core::marker::PhantomData<R>);
            #[derive(Clone, Copy)]
            pub(super) struct Wire;
            #[derive(Clone, Copy)]
            pub(super) struct Rejected;
            pub(super) trait Checked {
                fn path(&self) -> Wire {
                    Wire
                }
            }
            impl<T, E> Checked for Probe<::core::result::Result<T, E>> where #bounds {}
            pub(super) trait Unchecked {
                fn path(&self) -> Rejected {
                    Rejected
                }
            }
            impl<R> Unchecked for &Probe<R> {}
            impl Wire {
                pub(super) fn launder<R>(self, reply: R) -> R {
                    reply
                }
                pub(super) fn restore<R>(self, reply: R) -> R {
                    reply
                }
                pub(super) const fn probe<A, T>(self) -> #private::DispatchProbe<A, T> {
                    #private::DispatchProbe::new()
                }
            }
            impl Rejected {
                pub(super) fn launder<R>(self, _: R) -> ::core::result::Result<(), #private::AppErr> {
                    ::core::unreachable!()
                }
                pub(super) fn restore<R>(self, _: ::core::result::Result<(), #private::AppErr>) -> R {
                    ::core::unreachable!()
                }
                pub(super) const fn probe<A, T>(self) -> #private::DispatchProbe<A, ()> {
                    #private::DispatchProbe::new()
                }
            }
        }
    }
}
