//! facade 的 `Serialize`/`Deserialize` derive：应用只依赖 `kxed`，serde derive 生成的
//! `extern crate serde` 找不到 crate。derive 不能给原类型补 `#[serde(crate)]`，所以生成一个
//! 字段相同的影子类型交给 serde 的 `remote` derive，再把原类型的 trait 实现转发过去。

use crate::support::{facade_path, has_serde_crate_attr, CratePath};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{parse_macro_input, Attribute, Data, DeriveInput, Fields, Generics, Ident};

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Serialize,
    Deserialize,
}

pub(crate) fn expand(item: TokenStream, direction: Direction) -> TokenStream {
    let facade = match facade_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input = parse_macro_input!(item as DeriveInput);
    match render(input, &facade, direction) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn render(
    input: DeriveInput,
    facade: &CratePath,
    direction: Direction,
) -> syn::Result<proc_macro2::TokenStream> {
    // Deserialize 的借用生命周期要与 serde 推出的 `'de: 'a` 约束逐条一致，转发实现写不出来。
    if matches!(direction, Direction::Deserialize)
        && (!input.generics.params.is_empty() || input.generics.where_clause.is_some())
    {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "kxed Deserialize derive does not support generic types; derive kxed::serde::Deserialize and add #[serde(crate = \"kxed::serde\")]",
        ));
    }
    let name = &input.ident;
    let shadow = format_ident!("__KxedSerde{}", name);
    let serde = &facade.private;
    let serde = quote!(#serde::__serde);
    let crate_attr = (!has_serde_crate_attr(&input.attrs)).then(|| {
        let literal = facade.serde();
        quote!(#[serde(crate = #literal)])
    });
    let remote = syn::LitStr::new(&name.to_string(), name.span());
    let container = serde_attrs(&input.attrs);
    let body = shadow_body(&input.data, &shadow, &input.generics)?;
    let mut bounded = input.generics.clone();
    let type_params: Vec<_> = bounded
        .type_params()
        .map(|param| param.ident.clone())
        .collect();
    let predicates = &mut bounded.make_where_clause().predicates;
    for param in type_params {
        predicates.push(syn::parse_quote!(#param: #serde::Serialize));
    }
    let (impl_generics, ty_generics, where_clause) = bounded.split_for_impl();
    let (derive, forward) = match direction {
        Direction::Serialize => (
            quote!(#serde::Serialize),
            quote! {
                #[automatically_derived]
                impl #impl_generics #serde::Serialize for #name #ty_generics #where_clause {
                    fn serialize<__S>(&self, serializer: __S) -> ::core::result::Result<__S::Ok, __S::Error>
                    where
                        __S: #serde::Serializer,
                    {
                        #shadow::serialize(self, serializer)
                    }
                }
            },
        ),
        Direction::Deserialize => (
            quote!(#serde::Deserialize),
            quote! {
                #[automatically_derived]
                impl<'de> #serde::Deserialize<'de> for #name {
                    fn deserialize<__D>(deserializer: __D) -> ::core::result::Result<Self, __D::Error>
                    where
                        __D: #serde::Deserializer<'de>,
                    {
                        #shadow::deserialize(deserializer)
                    }
                }
            },
        ),
    };
    Ok(quote! {
        const _: () = {
            #[derive(#derive)]
            #crate_attr
            #[serde(remote = #remote)]
            #(#container)*
            #[allow(dead_code, non_camel_case_types, clippy::all)]
            #body

            #forward
        };
    })
}

fn shadow_body(
    data: &Data,
    shadow: &Ident,
    generics: &Generics,
) -> syn::Result<proc_macro2::TokenStream> {
    let where_clause = &generics.where_clause;
    Ok(match data {
        Data::Struct(data) => {
            let fields = shadow_fields(&data.fields);
            match &data.fields {
                Fields::Named(_) => quote!(struct #shadow #generics #where_clause #fields),
                Fields::Unnamed(_) => quote!(struct #shadow #generics #fields #where_clause;),
                Fields::Unit => quote!(struct #shadow #generics #where_clause;),
            }
        }
        Data::Enum(data) => {
            let variants = data.variants.iter().map(|variant| {
                let attrs = kept_attrs(&variant.attrs);
                let ident = &variant.ident;
                let fields = shadow_fields(&variant.fields);
                let discriminant = variant
                    .discriminant
                    .as_ref()
                    .map(|(_, value)| quote!(= #value));
                quote!(#(#attrs)* #ident #fields #discriminant)
            });
            quote!(enum #shadow #generics #where_clause { #(#variants,)* })
        }
        Data::Union(data) => {
            return Err(syn::Error::new_spanned(
                data.union_token,
                "kxed Serialize/Deserialize derive supports structs and enums only",
            ))
        }
    })
}

fn shadow_fields(fields: &Fields) -> proc_macro2::TokenStream {
    let shadow = fields.iter().map(|field| {
        let attrs = kept_attrs(&field.attrs);
        let ty = &field.ty;
        match &field.ident {
            Some(ident) => quote!(#(#attrs)* #ident: #ty),
            None => quote!(#(#attrs)* #ty),
        }
    });
    match fields {
        Fields::Named(_) => quote!({ #(#shadow,)* }),
        Fields::Unnamed(_) => quote!(( #(#shadow,)* )),
        Fields::Unit => quote!(),
    }
}

fn serde_attrs(attrs: &[Attribute]) -> Vec<&Attribute> {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
        .collect()
}

/// `cfg` 让影子类型与原类型裁剪出同一组字段与变体，其余属性属于别的 derive，不能带进影子类型。
fn kept_attrs(attrs: &[Attribute]) -> Vec<&Attribute> {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde") || attr.path().is_ident("cfg"))
        .collect()
}
