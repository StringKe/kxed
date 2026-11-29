use super::parse::{parse, DeriveKind};
use proc_macro2::TokenStream;
use quote::quote;
use syn::DeriveInput;

pub(crate) fn expand(input: &DeriveInput, root: &TokenStream) -> syn::Result<TokenStream> {
    let parsed = parse(input, DeriveKind::Slice)?;
    let ident = &parsed.ident;
    let entity = &parsed.entity;
    let sea_orm = quote!(#root::__private::sea_orm);

    let columns = parsed.fields.iter().map(|field| {
        let col = &field.column;
        quote!(<#entity as #sea_orm::EntityTrait>::Column::#col)
    });

    let day_field = parsed.fields.iter().find(|field| field.is_day);
    let day_column = match day_field {
        Some(field) => {
            let col = &field.column;
            quote!(::core::option::Option::Some(<#entity as #sea_orm::EntityTrait>::Column::#col))
        }
        None => quote!(::core::option::Option::None),
    };
    let day_body = match day_field {
        Some(field) => {
            let field_ident = &field.ident;
            quote!(#root::RollupDayValue::to_utc_day(&self.#field_ident))
        }
        None => quote!(::core::option::Option::None),
    };

    let conditions = parsed.fields.iter().map(|field| {
        let field_ident = &field.ident;
        let col = &field.column;
        if field.optional {
            quote! {
                if let ::core::option::Option::Some(ref value) = self.#field_ident {
                    condition = condition.add(<#entity as #sea_orm::EntityTrait>::Column::#col.eq(value.clone()));
                }
            }
        } else {
            quote! {
                condition = condition.add(<#entity as #sea_orm::EntityTrait>::Column::#col.eq(self.#field_ident.clone()));
            }
        }
    });

    Ok(quote! {
        impl #root::RollupSlice for #ident {
            type Entity = #entity;

            const COLUMNS: &'static [<Self::Entity as #sea_orm::EntityTrait>::Column] = &[#(#columns),*];
            const DAY_COLUMN: ::core::option::Option<<Self::Entity as #sea_orm::EntityTrait>::Column> = #day_column;

            fn to_condition(&self) -> #sea_orm::Condition {
                use #sea_orm::ColumnTrait as _;
                let mut condition = #sea_orm::Condition::all();
                #(#conditions)*
                condition
            }

            fn day(&self) -> ::core::option::Option<#root::UtcDay> {
                #day_body
            }
        }
    })
}
