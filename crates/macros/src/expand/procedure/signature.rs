use crate::support::context::{ContextMistake, context_mistake};
use crate::support::is_app_ctx;
use syn::{FnArg, Ident, Pat, ReturnType, Signature, Type};

/// `&AppCtx` 之后依次是零个或一个 `Found<E>`、零个或一个 input；参数按类型末段识别，类型别名认不出 `Found`。
pub(super) struct Parts<'a> {
    pub(super) ctx: Ident,
    /// resident 位置的 `&mut Resident` 参数。
    pub(super) state: Option<Ident>,
    pub(super) bound: Option<(Ident, &'a Type)>,
    pub(super) input: Option<(Ident, &'a Type)>,
    pub(super) output: &'a Type,
}

pub(super) fn classify<'a>(
    label: &str,
    sig: &'a Signature,
    resident: bool,
) -> syn::Result<Parts<'a>> {
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            sig,
            format!("#[{label}] requires an async function; write `async fn`"),
        ));
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &sig.generics,
            format!("#[{label}] does not support generic parameters"),
        ));
    }
    let ReturnType::Type(_, output) = &sig.output else {
        return Err(syn::Error::new(
            sig.ident.span(),
            format!("#[{label}] returns `Result<O, AppErr>`; write the return type"),
        ));
    };
    let mut arguments = Vec::new();
    for argument in &sig.inputs {
        let FnArg::Typed(typed) = argument else {
            return Err(syn::Error::new_spanned(
                argument,
                format!("#[{label}] is only supported on free functions without self"),
            ));
        };
        let Pat::Ident(binding) = &*typed.pat else {
            return Err(syn::Error::new_spanned(
                &typed.pat,
                format!("#[{label}] arguments must use simple identifier patterns"),
            ));
        };
        arguments.push((binding.ident.clone(), &*typed.ty));
    }
    let mut arguments = arguments.into_iter();
    let ctx = match arguments.next() {
        Some((ident, ty)) if is_app_ctx(ty) => ident,
        Some((_, ty))
            if matches!(
                context_mistake(ty, &["AppCtx"], &[]),
                ContextMistake::NamesContext(_)
            ) =>
        {
            return Err(syn::Error::new_spanned(
                ty,
                format!("#[{label}] takes `AppCtx` by shared reference; write `ctx: &AppCtx`"),
            ));
        }
        _ => {
            return Err(syn::Error::new(
                sig.ident.span(),
                format!("#[{label}] requires the first parameter to be `ctx: &AppCtx`"),
            ));
        }
    };
    let state = match resident {
        true => match arguments.next() {
            Some((ident, Type::Reference(reference))) if reference.mutability.is_some() => {
                Some(ident)
            }
            _ => {
                return Err(syn::Error::new(
                    sig.ident.span(),
                    format!(
                        "#[{label}(resident(..))] takes the resident as `&mut Type` right after `&AppCtx`"
                    ),
                ));
            }
        },
        false => None,
    };
    let mut bound = None;
    let mut input = None;
    for (ident, ty) in arguments {
        if is_found(ty) {
            if bound.is_some() || input.is_some() {
                return Err(syn::Error::new_spanned(
                    ty,
                    format!("#[{label}] takes at most one `Found<..>`, right after `&AppCtx`"),
                ));
            }
            bound = Some((ident, ty));
        } else if input.is_some() {
            return Err(syn::Error::new_spanned(
                ty,
                format!(
                    "#[{label}] takes at most one input parameter; put the fields in one input type"
                ),
            ));
        } else {
            input = Some((ident, ty));
        }
    }
    Ok(Parts {
        ctx,
        state,
        bound,
        input,
        output,
    })
}

fn is_found(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "Found")
}
