use crate::expand::IdType;
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{parse_quote, Attribute, Expr, ExprLit, Fields, FieldsNamed, Ident, ItemStruct, Lit};
use syn::{LitStr, Meta, Path, Token};

/// 字段名与 `DeriveEntityModel` 生成的 `Column` 变体名，顺序与 `kxed_core::audit::AUDIT_COLUMNS` 一致。
pub(crate) const FIELDS: [(&str, &str); 9] = [
    ("created_at", "CreatedAt"),
    ("created_by_id", "CreatedById"),
    ("created_by_type", "CreatedByType"),
    ("updated_at", "UpdatedAt"),
    ("updated_by_id", "UpdatedById"),
    ("updated_by_type", "UpdatedByType"),
    ("deleted_at", "DeletedAt"),
    ("deleted_by_id", "DeletedById"),
    ("deleted_by_type", "DeletedByType"),
];

/// 属性宏排在 derive 之后时拿不到 `Entity` 与 `Column`，报错会落在生成代码里，所以先在这里拒绝。
pub(crate) fn require_entity_model(model: &ItemStruct, name: &str) -> syn::Result<()> {
    if model.attrs.iter().any(derives_entity_model) {
        return Ok(());
    }
    Err(syn::Error::new(
        model.ident.span(),
        format!("#[{name}] must be placed above #[derive(DeriveEntityModel)]"),
    ))
}

/// `#[tenant]` 与 `#[lock_version]` 先展开的一个取走另一个一起展开：后展开的看不到前者，无法决定 `update_checked` 带不带租户参数。
pub(crate) fn take_sibling(model: &mut ItemStruct, name: &str) -> syn::Result<Option<TokenStream>> {
    let named = |attr: &Attribute| {
        attr.path()
            .segments
            .last()
            .is_some_and(|segment| segment.ident == name)
    };
    let Some(index) = model.attrs.iter().position(named) else {
        return Ok(None);
    };
    match model.attrs.remove(index).meta {
        Meta::Path(_) => Ok(Some(TokenStream::new())),
        Meta::List(list) => Ok(Some(list.tokens)),
        Meta::NameValue(pair) => Err(syn::Error::new_spanned(
            pair,
            format!("#[{name}] takes `(column = \"..\")` arguments"),
        )),
    }
}

pub(crate) fn table_name(model: &ItemStruct) -> syn::Result<LitStr> {
    require_entity_model(model, "audit")?;
    model.attrs.iter().find_map(table_name_in).ok_or_else(|| {
        syn::Error::new(
            model.ident.span(),
            "#[audit] requires #[sea_orm(table_name = \"...\")]",
        )
    })
}

/// 字段类型写成字面 `Option<..>`，`DeriveEntityModel` 按类型字符串推断可空列。
pub(crate) fn inject(model: &mut ItemStruct, id: IdType, audit: &TokenStream) -> syn::Result<()> {
    let Fields::Named(fields) = &mut model.fields else {
        return Err(syn::Error::new(
            model.ident.span(),
            "#[audit] requires a struct with named fields",
        ));
    };
    for ident in fields.named.iter().filter_map(|field| field.ident.as_ref()) {
        if FIELDS.iter().any(|(name, _)| ident == name) {
            return Err(syn::Error::new(
                ident.span(),
                format!("#[audit] injects `{ident}`; remove this field"),
            ));
        }
    }
    let at = quote!(#audit::DateTimeUtc);
    let id = id.field_type(audit);
    let types = [
        at.clone(),
        id.clone(),
        quote!(String),
        at.clone(),
        id.clone(),
        quote!(String),
        quote!(Option<#at>),
        quote!(Option<#id>),
        quote!(Option<String>),
    ];
    let injected = FIELDS.iter().zip(types).map(|((name, _), ty)| {
        let field = Ident::new(name, Span::call_site());
        quote!(#[sea_orm(column_name = #name)] pub #field: #ty)
    });
    let injected: FieldsNamed = parse_quote!({ #(#injected),* });
    fields.named.extend(injected.named);
    Ok(())
}

fn derives_entity_model(attr: &Attribute) -> bool {
    attr.path().is_ident("derive")
        && attr
            .parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
            .is_ok_and(|paths| {
                paths.iter().any(|path| {
                    path.segments
                        .last()
                        .is_some_and(|segment| segment.ident == "DeriveEntityModel")
                })
            })
}

fn table_name_in(attr: &Attribute) -> Option<LitStr> {
    if !attr.path().is_ident("sea_orm") {
        return None;
    }
    let metas = attr
        .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .ok()?;
    metas.into_iter().find_map(|meta| match meta {
        Meta::NameValue(pair) if pair.path.is_ident("table_name") => match pair.value {
            Expr::Lit(ExprLit {
                lit: Lit::Str(name),
                ..
            }) => Some(name),
            _ => None,
        },
        _ => None,
    })
}
