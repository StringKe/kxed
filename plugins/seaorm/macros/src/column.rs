use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::parse::Parser;
use syn::{Field, Fields, Ident, ItemStruct, LitStr, Type};

/// 解析 `#[name(column = "..")]`；`default` 为 `None` 时 `column` 必填。
pub(crate) fn argument(
    attr: TokenStream,
    name: &str,
    default: Option<&str>,
) -> syn::Result<LitStr> {
    let mut column = None;
    let parser = syn::meta::parser(|meta| {
        if !meta.path.is_ident("column") {
            let argument = meta.path.to_token_stream().to_string().replace(' ', "");
            return Err(meta.error(format!(
                "unsupported #[{name}] argument `{argument}`; expected column"
            )));
        }
        if column.is_some() {
            return Err(meta.error(format!(
                "duplicate #[{name}] argument `column`; keep a single `column = ..`"
            )));
        }
        column = Some(meta.value()?.parse::<LitStr>()?);
        Ok(())
    });
    parser.parse2(attr)?;
    match (column, default) {
        (Some(column), _) => Ok(column),
        (None, Some(default)) => Ok(LitStr::new(default, Span::call_site())),
        (None, None) => Err(syn::Error::new(
            Span::call_site(),
            format!("#[{name}] requires `column = \"<model field>\"`"),
        )),
    }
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
                format!("#[{name}] column `{wanted}` is not a field of this model"),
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

/// 与 `DeriveEntityModel` 给 `Column` 变体取名的规则一致：按 `_` 分段，每段首字母大写。
pub(crate) fn variant(column: &LitStr) -> Ident {
    let name: String = column
        .value()
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut letters = part.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
        })
        .collect();
    Ident::new(&name, column.span())
}
