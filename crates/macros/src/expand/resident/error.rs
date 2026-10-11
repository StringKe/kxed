//! Resident 错误类型：从 `activate` 签名推断，以及要求它能跨进程传输的编译期守卫。

use proc_macro2::TokenStream;
use quote::quote_spanned;
use syn::spanned::Spanned;
use syn::{GenericArgument, ImplItem, ItemImpl, PathArguments, ReturnType, Type};

pub(super) enum ActivateError {
    Concrete(Type),
    /// `Result<Self>` 这类单参数别名：错误类型留给展开处按别名解析。
    Alias(Type),
    Default,
}

/// 与 `#[task]` 同一守卫：结构体字段类型的泛型约束在 wfcheck 阶段失败，先于 `Resident::Error` 的约束报错；
/// 写成关联类型投影时 rustc 会下钻到 `dyn Error: Clone`，丢掉 `on_unimplemented`。
pub(super) fn serializable_error(private: &TokenStream, error: &TokenStream) -> TokenStream {
    quote_spanned! {error.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a Resident error: Resident errors cross processes and must be Serialize + Deserialize + Clone",
                label = "write `Result<Self, AppErr>` here, or derive Clone, Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; `activate` returns `Result<Self, AppErr>` or its own error type with `#[derive(Clone, Serialize, Deserialize)]`; the following 3 E0277 errors about `Clone`, `Deserialize<'de>` and `Serialize` have the same cause"
            )]
            trait ResidentErrorCrossesProcesses {}
            #[diagnostic::do_not_recommend]
            impl<E> ResidentErrorCrossesProcesses for E
            where
                E: #private::__serde::Serialize
                    + #private::__serde::de::DeserializeOwned
                    + ::core::clone::Clone,
            {
            }
            #[allow(dead_code)]
            struct ResidentErrorMustCrossProcesses<E: ResidentErrorCrossesProcesses>(E);
            #[allow(dead_code)]
            struct __KxedResidentErrorGuard(ResidentErrorMustCrossProcesses<#error>);
        };
    }
}

/// 探针在 impl 块外的 `const` 里展开，`Result<Self>` 里的 `Self` 要换成实现类型。
pub(super) fn replace_self(tokens: TokenStream, self_ty: &Type) -> TokenStream {
    use proc_macro2::{Group, TokenTree};
    tokens
        .into_iter()
        .flat_map(|tree| -> TokenStream {
            match tree {
                TokenTree::Ident(ident) if ident == "Self" => {
                    quote_spanned!(ident.span()=> #self_ty)
                }
                TokenTree::Group(group) => {
                    let mut replaced =
                        Group::new(group.delimiter(), replace_self(group.stream(), self_ty));
                    replaced.set_span(group.span());
                    TokenTree::Group(replaced).into()
                }
                other => other.into(),
            }
        })
        .collect()
}

/// 没写 `error = ..` 时与 `#[task]` 一样从签名取错误类型：`async fn activate` 返回 `Result<Self, E>` 的 `E`，
/// 单参数别名取别名里的错误类型；`E` 引用 `Self` 或返回 `impl Future` 时签名里没有具体类型，按缺省 `AppErr`。
pub(super) fn activate_error(input: &ItemImpl) -> ActivateError {
    let activate = input.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == "activate" => Some(function),
        _ => None,
    });
    let Some(ReturnType::Type(_, ty)) = activate.map(|function| &function.sig.output) else {
        return ActivateError::Default;
    };
    let Type::Path(path) = &**ty else {
        return ActivateError::Default;
    };
    let Some(segment) = path.path.segments.last() else {
        return ActivateError::Default;
    };
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return ActivateError::Default;
    };
    if segment.ident != "Result" {
        return ActivateError::Default;
    }
    match (arguments.args.len(), arguments.args.iter().nth(1)) {
        (1, _) => ActivateError::Alias((**ty).clone()),
        (2, Some(GenericArgument::Type(error))) if !refers_to_self(error) => {
            ActivateError::Concrete(error.clone())
        }
        _ => ActivateError::Default,
    }
}

/// `Self::Error` 与 `<Self as Resident>::Error` 都会让生成的 `type Error` 引用自身。
fn refers_to_self(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    match &path.qself {
        Some(qself) => refers_to_self(&qself.ty),
        None => path
            .path
            .segments
            .first()
            .is_some_and(|segment| segment.ident == "Self"),
    }
}

pub(super) fn is_app_err(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "AppErr" && segment.arguments.is_none())
}
