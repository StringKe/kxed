use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::parse::Parser;
use syn::{Attribute, Field, Fields, Ident, ItemStruct, LitStr, Type};

/// 解析 `#[name(column = "..")]`，不写时取 `default`。
pub(crate) fn argument(attr: TokenStream, name: &str, default: &str) -> syn::Result<LitStr> {
    let [column] = strings(attr, name, ["column"])?;
    Ok(column.unwrap_or_else(|| LitStr::new(default, Span::call_site())))
}

/// 解析只含字符串值的 `#[name(key = "..")]`，结果与 `keys` 同序。
pub(crate) fn strings<const N: usize>(
    attr: TokenStream,
    name: &str,
    keys: [&str; N],
) -> syn::Result<[Option<LitStr>; N]> {
    let mut values: [Option<LitStr>; N] = std::array::from_fn(|_| None);
    let parser = syn::meta::parser(|meta| {
        let Some(index) = keys.iter().position(|key| meta.path.is_ident(key)) else {
            let argument = meta.path.to_token_stream().to_string().replace(' ', "");
            return Err(meta.error(format!(
                "unsupported #[{name}] argument `{argument}`; expected {}",
                keys.join(" or ")
            )));
        };
        let key = keys[index];
        if values[index].is_some() {
            return Err(meta.error(format!(
                "duplicate #[{name}] argument `{key}`; keep a single `{key} = ..`"
            )));
        }
        values[index] = Some(meta.value()?.parse::<LitStr>()?);
        Ok(())
    });
    parser.parse2(attr)?;
    Ok(values)
}

pub(crate) fn field<'a>(
    model: &'a ItemStruct,
    column: &LitStr,
    name: &str,
) -> syn::Result<&'a Field> {
    let Fields::Named(fields) = &model.fields else {
        return Err(syn::Error::new(
            model.ident.span(),
            format!("#[{name}] requires a struct with named fields"),
        ));
    };
    let wanted = column.value();
    fields
        .named
        .iter()
        .find(|field| field.ident.as_ref().is_some_and(|ident| ident == &wanted))
        .ok_or_else(|| {
            syn::Error::new(
                column.span(),
                format!("#[{name}] column `{wanted}` is not a field of this model; name the field with #[{name}(column = \"<model field>\")]"),
            )
        })
}

/// 字段类型路径的最后一段，`DeriveEntityModel` 也按字面类型推断列类型。
pub(crate) fn type_name(field: &Field) -> Option<String> {
    match &field.ty {
        Type::Path(ty) if ty.qself.is_none() => ty
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

/// 与 `DeriveEntityModel` 给字段的 `Column` 变体取名的规则一致：有 `enum_name` 取它，否则去掉 `r#` 后转 UpperCamelCase；关键字再转义，`crate`、`self`、`Self` 加后缀 `_`，其余关键字写成 raw ident。
pub(crate) fn variant(field: &Field) -> Ident {
    let ident = field.ident.as_ref().expect("named field");
    let name = enum_name(&field.attrs)
        .unwrap_or_else(|| to_upper_camel_case(ident.to_string().trim_start_matches("r#")));
    if matches!(name.as_str(), "crate" | "self" | "Self") {
        Ident::new(&format!("{name}_"), ident.span())
    } else if syn::parse_str::<Ident>(&name).is_err() {
        Ident::new_raw(&name, ident.span())
    } else {
        Ident::new(&name, ident.span())
    }
}

/// 按 `heck::ToUpperCamelCase` 规则转换字段标识符，避免在 proc-macro 包引入额外第三方依赖。
pub(crate) fn to_upper_camel_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut capitalize = true;
    let mut prev_lower_or_digit = false;
    let mut prev_upper = false;
    while let Some(ch) = chars.next() {
        if !ch.is_alphanumeric() {
            capitalize = true;
            prev_lower_or_digit = false;
            prev_upper = false;
            continue;
        }
        let next_is_lower = chars.peek().is_some_and(|next| next.is_lowercase());
        let word_start = capitalize
            || (ch.is_uppercase() && prev_lower_or_digit)
            || (ch.is_uppercase() && prev_upper && next_is_lower);
        if word_start {
            out.extend(ch.to_uppercase());
            capitalize = false;
        } else {
            out.extend(ch.to_lowercase());
        }
        prev_upper = ch.is_uppercase();
        prev_lower_or_digit = ch.is_lowercase() || ch.is_numeric();
    }
    out
}

fn enum_name(attrs: &[Attribute]) -> Option<String> {
    let mut name = None;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("sea_orm")) {
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("enum_name") {
                name = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<syn::Expr>()?;
            }
            Ok(())
        });
    }
    name
}
