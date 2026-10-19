use crate::support::context::{context_mistake, rendered, ContextMistake};
use crate::support::is_app_ctx;
use proc_macro2::TokenStream;
use quote::quote_spanned;
use syn::spanned::Spanned;
use syn::{FnArg, GenericArgument, Ident, Pat, PathArguments, ReturnType, Signature, Type};

const MISSING_CONTEXT: &str =
    "#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx";

/// 首参写 `_` 时生成的调用入口仍要用它选路，换成这个名字。
pub(super) const CONTEXT_BINDING: &str = "__kxed_ctx";

/// 首参是上下文引用：调用方传任何 `AsRef<AppCtx>` 用于选路，函数体内它指执行进程的上下文。
/// 其余参数按声明顺序进入 wire payload。
pub(super) struct DispatchSignature<'a> {
    pub(super) ctx: Ident,
    pub(super) wire: Vec<(Ident, &'a Type)>,
    /// `Result<T, E>` 的 `T`；返回类型不是字面的 `Result<T, E>` 时为 `None`，本机执行经一次编解码往返。
    pub(super) ok: Option<&'a Type>,
}

fn ok_type(output: &ReturnType) -> Option<&Type> {
    let ReturnType::Type(_, ty) = output else {
        return None;
    };
    let Type::Path(path) = &**ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    if segment.ident != "Result" || arguments.args.len() != 2 {
        return None;
    }
    match arguments.args.first()? {
        GenericArgument::Type(ok) => Some(ok),
        _ => None,
    }
}

pub(super) fn classify(sig: &Signature) -> syn::Result<DispatchSignature<'_>> {
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            sig,
            "#[dispatch] requires an async function; write `async fn`",
        ));
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &sig.generics,
            "#[dispatch] does not support generic parameters; use concrete argument and return types",
        ));
    }
    if sig.constness.is_some()
        || matches!(sig.safety, syn::Safety::Unsafe(_))
        || sig.abi.is_some()
        || sig.variadic.is_some()
    {
        return Err(syn::Error::new_spanned(
            sig,
            "#[dispatch] requires a safe, non-const Rust async function; remove const, unsafe and extern",
        ));
    }
    let mut arguments = Vec::new();
    for argument in &sig.inputs {
        let typed = match argument {
            FnArg::Receiver(receiver) => {
                return Err(syn::Error::new_spanned(
                    receiver,
                    "#[dispatch] is only supported on free functions without self; move the function out of the impl block",
                ))
            }
            FnArg::Typed(typed) => typed,
        };
        let ident = match &*typed.pat {
            Pat::Ident(binding) if binding.subpat.is_none() => binding.ident.clone(),
            Pat::Wild(_) if arguments.is_empty() => syn::Ident::new(CONTEXT_BINDING, proc_macro2::Span::call_site()),
            _ => {
                return Err(syn::Error::new_spanned(
                    &typed.pat,
                    "#[dispatch] arguments must use simple identifier patterns; bind the value to a name and destructure it in the body",
                ))
            }
        };
        arguments.push((ident, &*typed.ty));
    }
    let mut arguments = arguments.into_iter();
    let ctx = match arguments.next() {
        Some((ident, ty)) if is_app_ctx(ty) => ident,
        Some((_, ty)) => return Err(syn::Error::new_spanned(ty, wrong_context(ty))),
        None => return Err(syn::Error::new(sig.ident.span(), MISSING_CONTEXT)),
    };
    Ok(DispatchSignature {
        ctx,
        wire: arguments.collect(),
        ok: ok_type(&sig.output),
    })
}

/// 守卫是结构体字段类型的泛型约束，在 wfcheck 阶段失败，排在 `DispatchReply` 的 serde 约束报错之前，
/// 返回 `kxed::Result` 时首行就给出改法，与 Task 的同类守卫一致。
pub(super) fn reply_guard(private: &TokenStream, output: &ReturnType) -> TokenStream {
    let ReturnType::Type(_, ty) = output else {
        return TokenStream::new();
    };
    quote_spanned! {ty.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a #[dispatch] return type: the reply crosses processes, so the value and the error must be Serialize + Deserialize",
                label = "write `Result<T, AppErr>` here, or derive Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; a #[dispatch] function returns `Result<T, AppErr>` or its own error type with `#[derive(Serialize, Deserialize)]`; the E0277 errors about `Deserialize<'de>` and `Serialize` that follow have the same cause"
            )]
            trait DispatchReplyCrossesProcesses {}
            #[diagnostic::do_not_recommend]
            impl<T, E> DispatchReplyCrossesProcesses for ::core::result::Result<T, E>
            where
                T: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
                E: #private::__serde::Serialize + #private::__serde::de::DeserializeOwned,
            {
            }
            #[allow(dead_code)]
            struct DispatchReplyMustCrossProcesses<R: DispatchReplyCrossesProcesses>(R);
            #[allow(dead_code)]
            struct __KxedDispatchReplyGuard(DispatchReplyMustCrossProcesses<#ty>);
        };
    }
}

fn wrong_context(ty: &Type) -> String {
    let advice = match context_mistake(ty, &["AppCtx"], &[]) {
        ContextMistake::NamesContext(_) => {
            "take the context by shared reference: write `ctx: &AppCtx`"
        }
        ContextMistake::Alias => "the type path must end in `AppCtx`, a type alias is not accepted",
        ContextMistake::Other => {
            "the first parameter is the context, write `ctx: &AppCtx` before the other arguments"
        }
    };
    format!(
        "#[dispatch] first parameter must be `&AppCtx`, found `{}`; {advice}",
        rendered(ty)
    )
}
