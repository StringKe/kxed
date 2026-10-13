use crate::{entity, path};
use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use syn::parse::Parser;
use syn::{Fields, Ident, ItemStruct, LitStr, Type};

pub(crate) fn tenant(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let column = column(attr)?;
    let model: ItemStruct = syn::parse2(item)?;
    entity::require_entity_model(&model, "tenant")?;
    let root = path::root("tenant")?;
    let tenant = quote!(#root::tenant);
    let key = key(&model, &column, &tenant)?;
    let variant = Ident::new(&upper_camel(&column.value()), column.span());
    Ok(quote! {
        #model

        impl #tenant::TenantScoped for Entity {
            const TENANT: Column = Column::#variant;
            const KEY: #tenant::TenantKey = #key;
        }
    })
}

fn column(attr: TokenStream) -> syn::Result<LitStr> {
    let mut column = None;
    let parser = syn::meta::parser(|meta| {
        if !meta.path.is_ident("column") {
            let name = meta.path.to_token_stream().to_string().replace(' ', "");
            return Err(meta.error(format!(
                "unsupported #[tenant] argument `{name}`; expected column"
            )));
        }
        if column.is_some() {
            return Err(
                meta.error("duplicate #[tenant] argument `column`; keep a single `column = ..`")
            );
        }
        column = Some(meta.value()?.parse::<LitStr>()?);
        Ok(())
    });
    parser.parse2(attr)?;
    column.ok_or_else(|| {
        syn::Error::new(
            proc_macro2::Span::call_site(),
            "#[tenant] requires `column = \"<model field>\"`",
        )
    })
}

/// 身份里的租户是字符串，按字段类型决定它怎样变成列值；字段类型写成字面 `i64`、`Uuid` 或 `String`。
fn key(model: &ItemStruct, column: &LitStr, tenant: &TokenStream) -> syn::Result<TokenStream> {
    let Fields::Named(fields) = &model.fields else {
        return Err(syn::Error::new(
            model.ident.span(),
            "#[tenant] requires a struct with named fields",
        ));
    };
    let name = column.value();
    let field = fields
        .named
        .iter()
        .find(|field| field.ident.as_ref().is_some_and(|ident| ident == &name))
        .ok_or_else(|| {
            syn::Error::new(
                column.span(),
                format!("#[tenant] column `{name}` is not a field of this model"),
            )
        })?;
    let last = match &field.ty {
        Type::Path(ty) if ty.qself.is_none() => ty.path.segments.last(),
        _ => None,
    };
    match last.map(|segment| segment.ident.to_string()).as_deref() {
        Some("i64") => Ok(quote!(#tenant::TenantKey::BigInt)),
        Some("Uuid") => Ok(quote!(#tenant::TenantKey::Uuid)),
        Some("String") => Ok(quote!(#tenant::TenantKey::Text)),
        _ => Err(syn::Error::new_spanned(
            &field.ty,
            "#[tenant] column must be i64, Uuid or String",
        )),
    }
}

/// 与 `DeriveEntityModel` 给 `Column` 变体取名的规则一致：按 `_` 分段，每段首字母大写。
fn upper_camel(field: &str) -> String {
    field
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut letters = part.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}
