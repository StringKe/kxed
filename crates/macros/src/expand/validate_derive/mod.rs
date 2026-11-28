//! facade 与 core 共用的 `Validate` derive：展开到 `#core::__garde::Validate`，应用无需额外依赖 `garde`，未标注 `#[garde(..)]` 的字段默认跳过校验。

mod rules;

use crate::support::core_path;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use rules::{emit_rule, parse_field_attrs};
use syn::{parse_macro_input, Attribute, Data, DeriveInput, Expr, Fields, Ident};

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let core = match core_path("#[derive(Validate)]") {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input = parse_macro_input!(item as DeriveInput);
    match render(&input, &core.private) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

struct ContainerAttrs {
    transparent: bool,
    custom: Vec<Expr>,
}

fn render(input: &DeriveInput, core: &Tokens) -> syn::Result<Tokens> {
    let garde = quote!(#core::__garde);
    let container = parse_container_attrs(&input.attrs)?;
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let body = if container.transparent {
        render_transparent(&garde, input)?
    } else {
        match &input.data {
            Data::Struct(data) => render_fields(&garde, &data.fields, |index, name| match name {
                Some(field) => quote!(&self.#field),
                None => {
                    let idx = syn::Index::from(index);
                    quote!(&self.#idx)
                }
            })?,
            Data::Enum(data) => render_enum(&garde, &data.variants)?,
            Data::Union(union) => {
                return Err(syn::Error::new_spanned(
                    union.union_token,
                    "#[derive(Validate)] supports structs and enums only",
                ));
            }
        }
    };
    let top_custom = container.custom.into_iter().map(|rule| {
        quote! {
            if let ::core::result::Result::Err(__err) = (#rule)(self, __kxed_ctx) {
                __kxed_report.append(__kxed_path(), __err);
            }
        }
    });
    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #garde::Validate for #ident #ty_generics #where_clause {
            type Context = ();

            #[allow(clippy::needless_borrow)]
            fn validate_into(
                &self,
                __kxed_ctx: &Self::Context,
                mut __kxed_path: &mut dyn ::core::ops::FnMut() -> #garde::Path,
                __kxed_report: &mut #garde::error::Report,
            ) {
                #(#top_custom)*
                #body
            }
        }
    })
}

fn render_transparent(garde: &Tokens, input: &DeriveInput) -> syn::Result<Tokens> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[garde(transparent)] is supported on single-field structs only",
        ));
    };
    if data.fields.len() != 1 {
        return Err(syn::Error::new_spanned(
            &data.fields,
            "#[garde(transparent)] requires a struct with exactly one field",
        ));
    }
    let field = data.fields.iter().next().expect("single field");
    let parsed = parse_field_attrs(&field.attrs)?;
    if parsed.skip {
        return Ok(quote!());
    }
    if !parsed.rules.is_empty() || !parsed.custom.is_empty() || parsed.rename.is_some() {
        return Err(syn::Error::new_spanned(
            field,
            "#[garde(transparent)] delegates directly to the inner field's Validate impl; remove field-level rules or drop `transparent`",
        ));
    }
    let binding = match &field.ident {
        Some(name) => quote!(&self.#name),
        None => quote!(&self.0),
    };
    Ok(quote! {
        #garde::validate::Validate::validate_into(
            #binding,
            __kxed_ctx,
            &mut __kxed_path,
            __kxed_report,
        );
    })
}

fn render_enum(
    garde: &Tokens,
    variants: &syn::punctuated::Punctuated<syn::Variant, syn::Token![,]>,
) -> syn::Result<Tokens> {
    let mut arms = Vec::new();
    for variant in variants {
        if let Some(attr) = variant.attrs.iter().find(|a| a.path().is_ident("garde")) {
            return Err(syn::Error::new_spanned(
                attr,
                "#[garde(..)] is not supported on enum variants; attach #[garde(..)] to the variant's fields instead",
            ));
        }
        let v_ident = &variant.ident;
        match &variant.fields {
            Fields::Unit => arms.push(quote!(Self::#v_ident => {})),
            Fields::Unnamed(unnamed) => {
                let bindings: Vec<Ident> = (0..unnamed.unnamed.len())
                    .map(|i| format_ident!("__field_{i}"))
                    .collect();
                let checks = render_fields(garde, &variant.fields, |i, _| {
                    let b = &bindings[i];
                    quote!(#b)
                })?;
                arms.push(quote!(Self::#v_ident(#(#bindings),*) => { #checks }));
            }
            Fields::Named(named) => {
                let bindings: Vec<&Ident> = named
                    .named
                    .iter()
                    .filter_map(|f| f.ident.as_ref())
                    .collect();
                let checks = render_fields(garde, &variant.fields, |_, name| {
                    let f = name.expect("named field");
                    quote!(#f)
                })?;
                arms.push(quote!(Self::#v_ident { #(#bindings),* } => { #checks }));
            }
        }
    }
    if arms.is_empty() {
        Ok(quote!())
    } else {
        Ok(quote!(match self { #(#arms,)* }))
    }
}

fn parse_container_attrs(attrs: &[Attribute]) -> syn::Result<ContainerAttrs> {
    let mut transparent = false;
    let mut custom = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("garde")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("allow_unvalidated") {
                Ok(())
            } else if meta.path.is_ident("transparent") {
                if transparent {
                    return Err(meta.error("duplicate `transparent` attribute"));
                }
                transparent = true;
                Ok(())
            } else if meta.path.is_ident("custom") {
                let content;
                syn::parenthesized!(content in meta.input);
                custom.push(content.parse()?);
                Ok(())
            } else {
                Err(meta.error(
                    "unsupported container #[garde(..)] attribute; use #[derive(kxed::garde::Validate)] for advanced container rules",
                ))
            }
        })?;
    }
    Ok(ContainerAttrs {
        transparent,
        custom,
    })
}

fn render_fields(
    garde: &Tokens,
    fields: &Fields,
    access: impl Fn(usize, Option<&Ident>) -> Tokens,
) -> syn::Result<Tokens> {
    let mut out = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let parsed = parse_field_attrs(&field.attrs)?;
        if parsed.skip || (parsed.rules.is_empty() && !parsed.dive && parsed.custom.is_empty()) {
            continue;
        }
        let binding = access(index, field.ident.as_ref());
        let step = match &field.ident {
            Some(ident) => {
                let key = parsed
                    .rename
                    .unwrap_or_else(|| ident.to_string().trim_start_matches("r#").to_owned());
                quote!(let mut __kxed_path = #garde::util::nested_path!(__kxed_path, #key);)
            }
            None => quote!(let mut __kxed_path = #garde::util::nested_path!(__kxed_path, #index);),
        };
        let rules = parsed.rules.iter().map(|rule| emit_rule(garde, rule));
        let customs = parsed.custom.iter().map(|func| {
            quote! {
                if let ::core::result::Result::Err(__err) = (#func)(__binding, __kxed_ctx) {
                    __kxed_report.append(__kxed_path(), __err);
                }
            }
        });
        let dive = parsed.dive.then(|| {
            quote! {
                #garde::validate::Validate::validate_into(
                    __binding,
                    __kxed_ctx,
                    &mut __kxed_path,
                    __kxed_report,
                );
            }
        });
        out.push(quote! {{
            let __binding = #binding;
            #step
            #(#rules)*
            #(#customs)*
            #dive
        }});
    }
    Ok(quote!(#(#out)*))
}
