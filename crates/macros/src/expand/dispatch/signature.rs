use crate::support::postcard::{reject_self_describing, reject_self_describing_return};
use syn::spanned::Spanned;
use syn::{FnArg, Ident, Pat, Signature, Type};

const MISSING_CONTEXT: &str =
    "#[dispatch] requires the first parameter to be the context, e.g. ctx: &AppCtx";

/// 首参是上下文引用：调用方传自己的 `&AppCtx` 用于选路，函数体内它指执行进程的上下文。
/// 其余参数按声明顺序进入 wire payload。
pub(super) struct DispatchSignature<'a> {
    pub(super) ctx: Ident,
    pub(super) ctx_ty: &'a Type,
    pub(super) wire: Vec<(Ident, &'a Type)>,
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
    let (ctx, ctx_ty) = match arguments.next() {
        Some((ident, ty @ Type::Reference(reference))) if reference.mutability.is_none() => {
            (ident, ty)
        }
        Some((_, ty)) => return Err(syn::Error::new(ty.span(), MISSING_CONTEXT)),
        None => return Err(syn::Error::new(sig.ident.span(), MISSING_CONTEXT)),
    };
    let wire: Vec<_> = arguments.collect();
    for (_, ty) in &wire {
        reject_self_describing(ty, "#[dispatch] arguments")?;
    }
    reject_self_describing_return(&sig.output, "#[dispatch] return types")?;
    Ok(DispatchSignature { ctx, ctx_ty, wire })
}
