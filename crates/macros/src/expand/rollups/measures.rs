use super::parse::{parse, DeriveKind};
use proc_macro2::TokenStream;
use quote::quote;
use syn::DeriveInput;

pub(crate) fn expand(input: &DeriveInput, root: &TokenStream) -> syn::Result<TokenStream> {
    let parsed = parse(input, DeriveKind::Measures)?;
    let ident = &parsed.ident;
    let entity = &parsed.entity;
    let sea_orm = quote!(#root::__private::sea_orm);

    let columns = parsed.fields.iter().map(|field| {
        let col = &field.column;
        quote!(<#entity as #sea_orm::EntityTrait>::Column::#col)
    });

    let zero_fields = parsed.fields.iter().map(|field| {
        let field_ident = &field.ident;
        match &field.default_expr {
            Some(expr) => quote!(#field_ident: #expr),
            None => quote!(#field_ident: ::core::default::Default::default()),
        }
    });

    let column_values = parsed.fields.iter().map(|field| {
        let field_ident = &field.ident;
        let col = &field.column;
        quote!((<#entity as #sea_orm::EntityTrait>::Column::#col, #sea_orm::Value::from(self.#field_ident.clone())))
    });

    let from_fields = parsed.fields.iter().map(|field| {
        let field_ident = &field.ident;
        let col = &field.column;
        quote!(#field_ident: row.try_get("", <#entity as #sea_orm::EntityTrait>::Column::#col.as_str())?)
    });

    let estimated = parsed.fields.iter().map(|field| {
        let field_ident = &field.ident;
        quote!(#root::__private::estimated_value_bytes(&#sea_orm::Value::from(self.#field_ident.clone())))
    });

    Ok(quote! {
        impl #root::RollupMeasures for #ident {
            type Entity = #entity;

            const COLUMNS: &'static [<Self::Entity as #sea_orm::EntityTrait>::Column] = &[#(#columns),*];

            fn zero() -> Self {
                Self {
                    #(#zero_fields),*
                }
            }

            fn to_column_values(
                &self,
            ) -> ::std::vec::Vec<(<Self::Entity as #sea_orm::EntityTrait>::Column, #sea_orm::Value)> {
                ::std::vec![#(#column_values),*]
            }

            fn from_query_result(
                row: &#sea_orm::QueryResult,
            ) -> ::core::result::Result<Self, #sea_orm::DbErr> {
                use #sea_orm::IdenStatic as _;
                ::core::result::Result::Ok(Self {
                    #(#from_fields),*
                })
            }

            fn estimated_bytes(&self) -> usize {
                let mut total = ::core::mem::size_of::<Self>();
                #(total = total.saturating_add(#estimated);)*
                total
            }
        }
    })
}
