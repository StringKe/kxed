use crate::support::postcard::{reject_self_describing, reject_self_describing_return};
use quote::ToTokens;
use syn::{FnArg, GenericArgument, Ident, Pat, PathArguments, ReturnType, Signature, Type};

const MISSING_CONTEXT: &str =
    "#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx";

/// 首参是上下文引用：调用方传任何 `AsRef<AppCtx>` 用于选路，函数体内它指执行进程的上下文。
/// 其余参数按声明顺序进入 wire payload。
pub(super) struct DispatchSignature<'a> {
    pub(super) ctx: Ident,
    pub(super) wire: Vec<(Ident, &'a Type)>,
    /// `Result<T, E>` 的 `T`；返回类型不是字面的 `Result<T, E>` 时为 `None`，本机执行只走 postcard。
    pub(super) ok: Option<&'a Type>,
}

/// 只接受末段为 `AppCtx` 的路径引用（如 `&kxed::AppCtx`）：别名或其他类型在宏里报一条错，而不是让 rustc 在展开后报出方向相反的类型错误。
fn is_app_ctx(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    if reference.mutability.is_some() {
        return false;
    }
    let Type::Path(path) = &*reference.elem else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "AppCtx" && segment.arguments.is_none())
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
        Some((_, ty)) => {
            return Err(syn::Error::new_spanned(
                ty,
                format!(
                    "#[dispatch] first parameter must be `&AppCtx`, found `{}`",
                    ty.to_token_stream().to_string().replace("& ", "&")
                ),
            ))
        }
        None => return Err(syn::Error::new(sig.ident.span(), MISSING_CONTEXT)),
    };
    let wire: Vec<_> = arguments.collect();
    for (_, ty) in &wire {
        reject_self_describing(ty, "#[dispatch] arguments")?;
    }
    reject_self_describing_return(&sig.output, "#[dispatch] return types")?;
    Ok(DispatchSignature {
        ctx,
        wire,
        ok: ok_type(&sig.output),
    })
}
