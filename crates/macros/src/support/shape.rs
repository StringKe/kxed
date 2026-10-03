//! wire 形状指纹的规范输入与哈希。规范串的计入项与边界写在 crate README。

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Attribute, Fields, ItemStruct, Meta, ReturnType, Token, Type};

/// 规范串的格式版本；改动计入项或写法时抬升，旧指纹整体失效而不是局部误判。
const SHAPE_FORMAT: &str = "kxed-shape-v1";

pub(crate) fn fingerprint(surface: &str, body: &str) -> u64 {
    fnv1a64(format!("{SHAPE_FORMAT};{surface};{body}").as_bytes())
}

/// 与 `kxed_core::fnv1a64` 同一算法；proc-macro crate 不依赖 kernel，只能各写一份。
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// 逐个 token 写出并以单空格分隔。不用 `TokenStream::to_string()`：
/// 它的空格随 rustc 的 proc_macro 实现变化，跨编译器版本会让同一定义得到不同指纹。
pub(crate) fn canonical(tokens: &TokenStream) -> String {
    let mut out = String::new();
    write_canonical(tokens, &mut out);
    out
}

fn write_canonical(tokens: &TokenStream, out: &mut String) {
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => push(out, &ident.unraw().to_string()),
            TokenTree::Punct(punct) => push(out, &punct.as_char().to_string()),
            TokenTree::Literal(literal) => push(out, &literal.to_string()),
            TokenTree::Group(group) => {
                let delimiters = match group.delimiter() {
                    Delimiter::Parenthesis => Some(("(", ")")),
                    Delimiter::Brace => Some(("{", "}")),
                    Delimiter::Bracket => Some(("[", "]")),
                    Delimiter::None => None,
                };
                if let Some((open, _)) = delimiters {
                    push(out, open);
                }
                write_canonical(&group.stream(), out);
                if let Some((_, close)) = delimiters {
                    push(out, close);
                }
            }
        }
    }
}

fn push(out: &mut String, text: &str) {
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(text);
}

pub(crate) fn type_text(ty: Option<&Type>) -> String {
    ty.map(|ty| canonical(&ty.to_token_stream()))
        .unwrap_or_else(|| "-".to_owned())
}

pub(crate) fn return_text(output: &ReturnType) -> String {
    match output {
        ReturnType::Default => "()".to_owned(),
        ReturnType::Type(_, ty) => canonical(&ty.to_token_stream()),
    }
}

/// 结构体形态、容器与字段的 serde 属性、字段名和字段类型；doc、可见性与其他属性不影响 wire。
pub(crate) fn struct_body(input: &ItemStruct) -> String {
    let mut body = String::from("serde=");
    body.push_str(&serde_attributes(&input.attrs));
    body.push(';');
    body.push_str(match &input.fields {
        Fields::Named(_) => "named;",
        Fields::Unnamed(_) => "tuple;",
        Fields::Unit => "unit;",
    });
    for (index, field) in input.fields.iter().enumerate() {
        let name = field
            .ident
            .as_ref()
            .map(|ident| ident.unraw().to_string())
            .unwrap_or_else(|| index.to_string());
        body.push_str(&serde_attributes(&field.attrs));
        body.push('|');
        body.push_str(&name);
        body.push(':');
        body.push_str(&type_text(Some(&field.ty)));
        body.push(';');
    }
    body
}

/// `crate = ..` 只决定 derive 引用哪份 serde，两种 consumer 写法不应得到不同指纹。
fn serde_attributes(attrs: &[Attribute]) -> String {
    let mut parts = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        let Meta::List(list) = &attr.meta else {
            continue;
        };
        match Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone()) {
            Ok(items) => parts.extend(
                items
                    .iter()
                    .filter(|item| !item.path().is_ident("crate"))
                    .map(|item| canonical(&item.to_token_stream())),
            ),
            Err(_) => parts.push(canonical(&list.tokens)),
        }
    }
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::{canonical, fnv1a64, struct_body};
    use quote::quote;

    #[test]
    fn canonical_text_ignores_source_spacing_and_raw_prefixes() {
        assert_eq!(canonical(&quote!(Vec<u8>)), "Vec < u8 >");
        assert_eq!(canonical(&quote!(Vec<u8>)), "Vec < u8 >");
        assert_eq!(canonical(&quote!(r#type)), "type");
        assert_eq!(canonical(&quote!([u8; 4])), "[ u8 ; 4 ]");
    }

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn struct_body_drops_serde_crate_but_keeps_other_serde_attributes() {
        let plain: syn::ItemStruct = syn::parse_quote! {
            #[serde(rename_all = "camelCase")]
            struct Notice { #[serde(default)] id: u32 }
        };
        let with_crate: syn::ItemStruct = syn::parse_quote! {
            #[serde(rename_all = "camelCase", crate = "kxed::serde")]
            pub struct Notice { #[serde(default)] pub id: u32 }
        };
        assert_eq!(struct_body(&plain), struct_body(&with_crate));
        assert!(struct_body(&plain).contains("rename_all"));
    }
}
