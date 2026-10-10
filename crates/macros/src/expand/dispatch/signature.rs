use crate::support::is_app_ctx;
use quote::ToTokens;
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

/// 标准库与 kxed 自己的类型名不会是 `AppCtx` 的别名，报错不提别名，免得把排查方向带偏。
const NOT_ALIASES: &[&str] = &[
    "bool",
    "char",
    "str",
    "String",
    "Vec",
    "Box",
    "Option",
    "Result",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "Ws",
    "Tcp",
    "Udp",
    "TaskCtx",
    "MapCtx",
    "ReduceCtx",
    "ResidentCtx",
];

/// 宏只看语法，认不出 `type Ctx = AppCtx`；按首参的写法给出最可能的改法。
fn wrong_context(ty: &Type) -> String {
    let found = ty.to_token_stream().to_string().replace("& ", "&");
    let (shared, inner) = match ty {
        Type::Reference(reference) => (reference.mutability.is_none(), &*reference.elem),
        other => (false, other),
    };
    let Type::Path(path) = inner else {
        return format!("#[dispatch] first parameter must be `&AppCtx`, found `{found}`; the first parameter is the context, write `ctx: &AppCtx` before the other arguments");
    };
    let segments = &path.path.segments;
    let last = segments
        .last()
        .map(|segment| (segment.ident.to_string(), segment.arguments.is_none()));
    let plain = path.qself.is_none() && last.as_ref().is_some_and(|(_, bare)| *bare);
    match last {
        Some((name, _)) if plain && name == "AppCtx" => {
            format!("#[dispatch] first parameter must be `&AppCtx`, found `{found}`; take the context by shared reference: write `ctx: &AppCtx`")
        }
        Some((name, _))
            if plain && shared && segments.len() == 1 && !NOT_ALIASES.contains(&name.as_str()) =>
        {
            format!("#[dispatch] first parameter must be `&AppCtx`, found `{found}`; the type path must end in `AppCtx`, a type alias is not accepted")
        }
        _ => format!("#[dispatch] first parameter must be `&AppCtx`, found `{found}`; the first parameter is the context, write `ctx: &AppCtx` before the other arguments"),
    }
}
