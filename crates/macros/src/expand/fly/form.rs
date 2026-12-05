use super::attrs::{named_fields, parse_form_field, FormField};
use crate::support::FlyPaths;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::DeriveInput;

pub(crate) fn expand(input: &DeriveInput, paths: &FlyPaths) -> syn::Result<TokenStream> {
    let named = named_fields(input, "FlyForm")?;
    let fields: Vec<FormField> = named
        .named
        .iter()
        .map(parse_form_field)
        .collect::<syn::Result<_>>()?;

    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let livecell = &paths.livecell;
    let serde_json = &paths.serde_json;

    let field_keys: Vec<&str> = fields
        .iter()
        .filter(|field| !field.is_skipped)
        .map(|field| field.key.as_str())
        .collect();

    let mut extracts = Vec::with_capacity(fields.len());
    let mut assigns = Vec::with_capacity(fields.len());

    for (index, field) in fields.iter().enumerate() {
        let field_ident = &field.ident;
        let field_ty = &field.ty;
        let slot = format_ident!("__fly_field_{index}");

        if field.is_skipped {
            extracts.push(quote! {
                let #slot: ::core::option::Option<#field_ty> =
                    ::core::option::Option::Some(::core::default::Default::default());
            });
            assigns.push(quote!(#field_ident: #slot.unwrap()));
            continue;
        }

        let key = &field.key;
        let normalize = if field.is_trimmed {
            quote! {
                let raw = match raw {
                    #serde_json::Value::String(text) => {
                        #serde_json::Value::String(text.trim().to_owned())
                    }
                    #serde_json::Value::Array(items) => {
                        #serde_json::Value::Array(
                            items
                                .into_iter()
                                .map(|item| match item {
                                    #serde_json::Value::String(text) => {
                                        #serde_json::Value::String(text.trim().to_owned())
                                    }
                                    other => other,
                                })
                                .collect(),
                        )
                    }
                    other => other,
                };
            }
        } else {
            quote!()
        };

        let missing_branch = if field.is_default {
            quote! {
                ::core::option::Option::None => {
                    ::core::option::Option::Some(::core::default::Default::default())
                }
            }
        } else {
            quote! {
                ::core::option::Option::None => {
                    match #serde_json::from_value::<#field_ty>(#serde_json::Value::Null) {
                        ::core::result::Result::Ok(value) => ::core::option::Option::Some(value),
                        ::core::result::Result::Err(error) => {
                            errors
                                .entry(::std::string::String::from(#key))
                                .or_default()
                                .push(::std::string::ToString::to_string(&error));
                            ::core::option::Option::None
                        }
                    }
                }
            }
        };

        extracts.push(quote! {
            let #slot: ::core::option::Option<#field_ty> = match map.get(#key) {
                ::core::option::Option::Some(value) => {
                    let raw = value.clone();
                    #normalize
                    match #serde_json::from_value::<#field_ty>(raw) {
                        ::core::result::Result::Ok(parsed) => ::core::option::Option::Some(parsed),
                        ::core::result::Result::Err(error) => {
                            errors
                                .entry(::std::string::String::from(#key))
                                .or_default()
                                .push(::std::string::ToString::to_string(&error));
                            ::core::option::Option::None
                        }
                    }
                }
                #missing_branch
            };
        });
        assigns.push(quote!(#field_ident: #slot.unwrap()));
    }

    Ok(quote! {
        impl #impl_generics #ident #ty_generics #where_clause {
            pub const FIELD_NAMES: &'static [&'static str] = &[#(#field_keys),*];

            pub fn from_fly_map(
                map: &#serde_json::Map<::std::string::String, #serde_json::Value>,
            ) -> ::core::result::Result<Self, #livecell::FieldErrors> {
                let mut errors = #livecell::FieldErrors::new();
                #(#extracts)*
                if !errors.is_empty() {
                    return ::core::result::Result::Err(errors);
                }
                ::core::result::Result::Ok(Self {
                    #(#assigns),*
                })
            }

            pub fn from_fly_payload_errors(
                payload: &#serde_json::Value,
            ) -> ::core::result::Result<Self, #livecell::FieldErrors> {
                match payload.as_object() {
                    ::core::option::Option::Some(map) => Self::from_fly_map(map),
                    ::core::option::Option::None => {
                        let mut errors = #livecell::FieldErrors::new();
                        errors
                            .entry(::std::string::String::from("_form"))
                            .or_default()
                            .push(::std::string::String::from(
                                "form payload must be a JSON object",
                            ));
                        ::core::result::Result::Err(errors)
                    }
                }
            }

            pub fn from_fly_payload(
                payload: &#serde_json::Value,
            ) -> ::core::result::Result<Self, #livecell::fly::ResourceError> {
                match Self::from_fly_payload_errors(payload) {
                    ::core::result::Result::Ok(form) => ::core::result::Result::Ok(form),
                    ::core::result::Result::Err(errors) => {
                        match #livecell::fly::ResourceError::from_validation(errors) {
                            ::core::option::Option::Some(error) => {
                                ::core::result::Result::Err(error)
                            }
                            ::core::option::Option::None => ::core::result::Result::Err(
                                #livecell::fly::ResourceError::invalid("invalid form payload"),
                            ),
                        }
                    }
                }
            }
        }
    })
}
