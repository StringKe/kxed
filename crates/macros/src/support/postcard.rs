use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{ItemStruct, Meta, Token};

/// postcard 按位置编解码且不支持长度未知的 map；这两种字段属性能编译，
/// 却要到第一次编码或对端解码时才失败，宏在编译期就拒绝。
pub(crate) fn reject_postcard_incompatible(input: &ItemStruct, attribute: &str) -> syn::Result<()> {
    for field in &input.fields {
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
