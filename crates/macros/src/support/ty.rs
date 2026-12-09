//! 宏展开期共享的 `syn::Type` 路径匹配与 `Option`/`Result` 泛型解包助手。

use syn::punctuated::Punctuated;
use syn::{GenericArgument, PathArguments, PathSegment, Token, Type};

/// 取路径类型的末段；非路径类型返回 `None`。
pub(crate) fn last_segment(ty: &Type) -> Option<&PathSegment> {
    let Type::Path(path) = ty else {
        return None;
    };
    path.path.segments.last()
}

/// 取不带 `qself` 限定路径类型的末段。
pub(crate) fn last_unqualified_segment(ty: &Type) -> Option<&PathSegment> {
    let Type::Path(path) = ty else {
        return None;
    };
    path.qself.is_none().then(|| path.path.segments.last())?
}

/// 仅当尖括号泛型参数恰有 1 个且为类型参数时返回它。
pub(crate) fn single_type_arg(arguments: &PathArguments) -> Option<&Type> {
    let PathArguments::AngleBracketed(angle) = arguments else {
        return None;
    };
    let mut args = angle.args.iter();
    match (args.next(), args.next()) {
        (Some(GenericArgument::Type(ty)), None) => Some(ty),
        _ => None,
    }
}

/// 取末段尖括号参数中的第一个类型参数（例如 `Result<O, E>` 的 `O` 或 `Streamed<T>` 的 `T`）。
pub(crate) fn first_generic_type(ty: &Type) -> Option<&Type> {
    let PathArguments::AngleBracketed(arguments) = &last_segment(ty)?.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

/// 若 `ty` 末段为 `Option<T>`（单一类型参数），返回内部 `T`。
#[cfg(any(feature = "rollups", feature = "settings"))]
pub(crate) fn unwrap_option(ty: &Type) -> Option<&Type> {
    let segment = last_segment(ty)?;
    if segment.ident != "Option" {
        return None;
    }
    single_type_arg(&segment.arguments)
}

/// 判断 `ty` 是否为末段名为 `Result` 的路径类型。
pub(crate) fn is_result(ty: &Type) -> bool {
    last_segment(ty).is_some_and(|segment| segment.ident == "Result")
}

/// 若 `ty` 末段为 `Result<...>`，返回尖括号内的泛型参数列表。
pub(crate) fn result_args(ty: &Type) -> Option<&Punctuated<GenericArgument, Token![,]>> {
    let segment = last_segment(ty)?;
    if segment.ident != "Result" {
        return None;
    }
    match &segment.arguments {
        PathArguments::AngleBracketed(angle) => Some(&angle.args),
        _ => None,
    }
}

/// 若 `ty` 为双参数 `Result<T, E>`，返回成功类型 `T`。
pub(crate) fn result_ok_type(ty: &Type) -> Option<&Type> {
    let args = result_args(ty)?;
    if args.len() != 2 {
        return None;
    }
    match args.first()? {
        GenericArgument::Type(ok) => Some(ok),
        _ => None,
    }
}
