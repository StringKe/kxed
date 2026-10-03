use quote::ToTokens;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{GenericArgument, ItemStruct, Meta, PathArguments, ReturnType, Token, Type};

/// postcard 不自描述，靠 `deserialize_any` 解码的动态值类型能编译却在对端解码时失败。
/// 宏只看得到语法，按路径里的 crate 名与最后一段识别，别名与 `use` 后的短名识别不到。
const SELF_DESCRIBING: &[(&str, &[&str])] = &[
    ("serde_json", &["Value", "Map", "Number", "RawValue"]),
    ("toml", &["Value", "Table"]),
    ("serde_yaml", &["Value", "Mapping", "Number"]),
    ("ciborium", &["Value"]),
    ("rmpv", &["Value"]),
];

/// postcard 按位置编解码且不支持长度未知的 map；这两种字段属性能编译，
/// 却要到第一次编码或对端解码时才失败，宏在编译期就拒绝。
pub(crate) fn reject_postcard_incompatible(input: &ItemStruct, attribute: &str) -> syn::Result<()> {
    for field in &input.fields {
        reject_self_describing(&field.ty, &format!("#[{attribute}] fields"))?;
        for attr in field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("serde"))
        {
            let Meta::List(list) = &attr.meta else {
                continue;
            };
            let Ok(items) =
                Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
            else {
                continue;
            };
            for item in &items {
                if item.path().is_ident("flatten") {
                    return Err(syn::Error::new_spanned(
                        item,
                        format!("#[{attribute}] fields cannot use #[serde(flatten)] because postcard cannot encode maps of unknown length; declare the inner fields directly or keep the inner value as a named field"),
                    ));
                }
                if item.path().is_ident("skip_serializing_if") {
                    return Err(syn::Error::new_spanned(
                        item,
                        format!("#[{attribute}] fields cannot use #[serde(skip_serializing_if = ..)] because postcard decodes by position and a skipped field shifts every later field; always serialize the field, for example as an Option"),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn reject_self_describing_return(output: &ReturnType, place: &str) -> syn::Result<()> {
    match output {
        ReturnType::Default => Ok(()),
        ReturnType::Type(_, ty) => reject_self_describing(ty, place),
    }
}

/// 逐层检查泛型参数、引用、元组、数组与切片里写出的类型。
pub(crate) fn reject_self_describing(ty: &Type, place: &str) -> syn::Result<()> {
    match ty {
        Type::Path(path) => {
            if let Some(qself) = &path.qself {
                reject_self_describing(&qself.ty, place)?;
            }
            if is_self_describing(&path.path) {
                let written = path.path.to_token_stream().to_string().replace(' ', "");
                return Err(syn::Error::new_spanned(
                    path,
                    format!("{place} cannot use `{written}` because postcard is not self-describing and cannot decode types that rely on deserialize_any; use a concrete struct or enum, or carry the document as a String"),
                ));
            }
            for segment in &path.path.segments {
                let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                    continue;
                };
                for argument in &arguments.args {
                    if let GenericArgument::Type(inner) = argument {
                        reject_self_describing(inner, place)?;
                    }
                }
            }
            Ok(())
        }
        Type::Reference(reference) => reject_self_describing(&reference.elem, place),
        Type::Array(array) => reject_self_describing(&array.elem, place),
        Type::Slice(slice) => reject_self_describing(&slice.elem, place),
        Type::Paren(paren) => reject_self_describing(&paren.elem, place),
        Type::Group(group) => reject_self_describing(&group.elem, place),
        Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .try_for_each(|elem| reject_self_describing(elem, place)),
        _ => Ok(()),
    }
}

fn is_self_describing(path: &syn::Path) -> bool {
    let mut idents: Vec<String> = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    let Some(last) = idents.pop() else {
        return false;
    };
    SELF_DESCRIBING.iter().any(|(krate, names)| {
        names.contains(&last.as_str()) && idents.iter().any(|segment| segment == krate)
    })
}
