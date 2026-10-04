use crate::support::postcard::{reject_self_describing, reject_self_describing_return};
use syn::{FnArg, Ident, Pat, Signature, Type};

/// 公开入口插在首位的调用方上下文参数名；选路从它的 `AppState` 取 runtime。
pub(super) const CALLER_CTX: &str = "app";

/// 参数分成两类：业务参数按声明顺序进入 wire payload；handler 声明的 `AppCtx` 参数不进 wire，
/// 由执行进程注入，公开入口改以首参 `app: &AppCtx` 接收调用方上下文。
pub(super) struct DispatchSignature<'a> {
    pub(super) wire: Vec<(Ident, &'a Type)>,
    pub(super) call_args: Vec<Ident>,
    pub(super) ctx: Option<Ident>,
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
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
    {
        return Err(syn::Error::new_spanned(
            sig,
            "#[dispatch] requires a safe, non-const Rust async function; remove const, unsafe and extern",
        ));
    }
    let mut wire = Vec::new();
    let mut call_args = Vec::new();
    let mut ctx = None;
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
        if is_app_ctx(&typed.ty) {
            if ctx.is_some() {
                return Err(syn::Error::new_spanned(
                    typed,
                    "#[dispatch] accepts at most one AppCtx argument; remove the extra one",
                ));
            }
            ctx = Some(ident.clone());
        } else {
            if ident == CALLER_CTX {
                return Err(syn::Error::new_spanned(
                    &typed.pat,
                    "#[dispatch] reserves the argument name `app` for the caller's &AppCtx; rename this argument",
                ));
            }
            wire.push((ident.clone(), &*typed.ty));
        }
        call_args.push(ident);
    }
    for (_, ty) in &wire {
        reject_self_describing(ty, "#[dispatch] arguments")?;
    }
    reject_self_describing_return(&sig.output, "#[dispatch] return types")?;
    Ok(DispatchSignature {
        wire,
        call_args,
        ctx,
    })
}

/// 宏只能看到语法：按类型路径最后一段识别 `AppCtx`，类型别名识别不到。
pub(super) fn is_app_ctx(ty: &Type) -> bool {
    match ty {
        Type::Path(path) if path.qself.is_none() => path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "AppCtx" && segment.arguments.is_none()),
        _ => false,
    }
}
