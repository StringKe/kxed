use super::attrs::{
    named_fields, parse_record_field, parse_struct_attrs, to_screaming_snake, to_snake_case,
    RecordField,
};
use crate::support::FlyPaths;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::DeriveInput;

pub(crate) fn expand(input: &DeriveInput, paths: &FlyPaths) -> syn::Result<TokenStream> {
    let struct_attrs = parse_struct_attrs(&input.attrs)?;
    let named = named_fields(input, "FlyRecord")?;
    let fields: Vec<RecordField> = named
        .named
        .iter()
        .map(parse_record_field)
        .collect::<syn::Result<_>>()?;

    let id_field = resolve_id_field(input, &fields)?;
    let visible_fields: Vec<&RecordField> =
        fields.iter().filter(|field| !field.is_skipped).collect();

    let ident = &input.ident;
    let vis = &input.vis;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let livecell = &paths.livecell;
    let serde_json = &paths.serde_json;

    let id_ident = &id_field.ident;
    let id_key = &id_field.key;

    let fields_mod_ident = struct_attrs
        .fields_mod
        .unwrap_or_else(|| format_ident!("{}_fields", to_snake_case(&ident.to_string())));

    let const_defs: Vec<TokenStream> = visible_fields
        .iter()
        .map(|field| {
            let const_name = format_ident!("{}", to_screaming_snake(&field.key));
            let key = &field.key;
            quote!(pub const #const_name: &str = #key;)
        })
        .collect();

    let field_keys: Vec<&str> = visible_fields
        .iter()
        .map(|field| field.key.as_str())
        .collect();

    let map_inserts: Vec<TokenStream> = visible_fields
        .iter()
        .map(|field| {
            let field_ident = &field.ident;
            let key = &field.key;
            quote! {
                map.insert(
                    ::std::string::String::from(#key),
                    #serde_json::to_value(&self.#field_ident)?,
                );
            }
        })
        .collect();

    let row_cells: Vec<TokenStream> = visible_fields
        .iter()
        .map(|field| {
            let field_ident = &field.ident;
            quote! {
                #serde_json::to_value(&self.#field_ident)
                    .ok()
                    .map(|value| #livecell::sdui::cell_text(::core::option::Option::Some(&value)))
                    .unwrap_or_default()
            }
        })
        .collect();

    Ok(quote! {
        #[allow(dead_code)]
        #vis mod #fields_mod_ident {
            pub const KEY: &str = #id_key;
            pub const ALL: &[&str] = &[#(#field_keys),*];
            #(#const_defs)*
        }

        impl #impl_generics #ident #ty_generics #where_clause {
            pub const KEY_FIELD: &'static str = #id_key;
            pub const FIELD_NAMES: &'static [&'static str] = &[#(#field_keys),*];

            pub fn fly_id(&self) -> ::std::string::String {
                ::std::string::ToString::to_string(&self.#id_ident)
            }

            pub fn to_fly_map(
                &self,
            ) -> ::core::result::Result<
                #serde_json::Map<::std::string::String, #serde_json::Value>,
                #serde_json::Error,
            > {
                let mut map = #serde_json::Map::new();
                #(#map_inserts)*
                ::core::result::Result::Ok(map)
            }

            pub fn from_fly_map(
                map: &#serde_json::Map<::std::string::String, #serde_json::Value>,
            ) -> ::core::result::Result<Self, #serde_json::Error> {
                #serde_json::from_value(#serde_json::Value::Object(map.clone()))
            }

            pub fn from_fly_value(
                value: &#serde_json::Value,
            ) -> ::core::result::Result<Self, #serde_json::Error> {
                #serde_json::from_value(value.clone())
            }

            pub fn to_fly_record(
                &self,
            ) -> ::core::result::Result<#livecell::sdui::table::Record, #serde_json::Error> {
                let map = self.to_fly_map()?;
                ::core::result::Result::Ok(#livecell::sdui::table::Record::new(
                    self.fly_id(),
                    #serde_json::Value::Object(map),
                ))
            }

            pub fn from_fly_record(
                record: &#livecell::sdui::table::Record,
            ) -> ::core::result::Result<Self, #serde_json::Error> {
                Self::from_fly_value(record.value())
            }

            pub fn into_row(&self) -> ::std::vec::Vec<::std::string::String> {
                ::std::vec![#(#row_cells),*]
            }

            pub fn project_cells(
                &self,
                columns: &[&str],
            ) -> ::std::vec::Vec<::std::string::String> {
                let map = match self.to_fly_map() {
                    ::core::result::Result::Ok(map) => map,
                    ::core::result::Result::Err(_) => return ::std::vec![::std::string::String::new(); columns.len()],
                };
                columns
                    .iter()
                    .map(|column| #livecell::sdui::cell_text(map.get(*column)))
                    .collect()
            }
        }
    })
}

fn resolve_id_field<'a>(
    input: &DeriveInput,
    fields: &'a [RecordField],
) -> syn::Result<&'a RecordField> {
    let marked: Vec<&RecordField> = fields.iter().filter(|field| field.is_id).collect();
    if marked.len() > 1 {
        return Err(syn::Error::new_spanned(
            &marked[1].ident,
            "#[derive(FlyRecord)] allows at most one #[fly(id)] field",
        ));
    }
    if let Some(field) = marked.first() {
        return Ok(*field);
    }
    if let Some(field) = fields
        .iter()
        .find(|field| !field.is_skipped && field.key == "id")
    {
        return Ok(field);
    }
    Err(syn::Error::new_spanned(
        &input.ident,
        "#[derive(FlyRecord)] requires a field marked #[fly(id)] or named `id`",
    ))
}
