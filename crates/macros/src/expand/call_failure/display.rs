use super::{wildcard, Outcome, Outcomes};
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{DeriveInput, Fields, Ident, LitStr};

/// 任一变体写了 `message` 才生成 `Display` 与 `std::error::Error`，否则留给应用（例如 thiserror）实现。
/// `transparent` 变体的文案与 `source()` 都取自字段。
pub(super) fn generate(
    input: &DeriveInput,
    outcomes: &Outcomes<'_>,
    predicates: &[TokenStream2],
) -> syn::Result<TokenStream2> {
    let requested = outcomes.iter().any(|(_, outcome)| {
        matches!(
            outcome,
            Outcome::Declared {
                message: Some(_),
                ..
            }
        )
    });
    if !requested {
        return Ok(TokenStream2::new());
    }
    let mut texts = Vec::new();
    let mut sources = Vec::new();
    for (variant, outcome) in outcomes {
        let name = &variant.ident;
        match outcome {
            Outcome::Declared {
                message: Some(message),
                ..
            } => {
                let (pattern, text) = bind_fields(name, &variant.fields, message);
                texts.push(quote!(#pattern => ::core::write!(__formatter, #text)));
                let any = wildcard(&quote!(Self), name, &variant.fields);
                sources.push(quote!(#any => ::core::option::Option::None));
            }
            Outcome::Declared { message: None, .. } => {
                return Err(syn::Error::new_spanned(
                    name,
                    "another variant declares message, so every non-transparent variant needs message = \"..\"",
                ));
            }
            Outcome::Transparent { member, .. } => {
                let pattern = quote!(Self::#name { #member: __inner, .. });
                texts.push(quote!(#pattern => ::core::fmt::Display::fmt(__inner, __formatter)));
                sources.push(quote!(#pattern => ::std::error::Error::source(__inner)));
            }
        }
    }
    let ident = &input.ident;
    let (impl_generics, ty_generics, _) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::core::fmt::Display for #ident #ty_generics where #(#predicates,)* {
            #[allow(unused_variables)]
            fn fmt(&self, __formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                match self {
                    #(#texts,)*
                }
            }
        }

        impl #impl_generics ::std::error::Error for #ident #ty_generics where #(#predicates,)* {
            fn source(&self) -> ::core::option::Option<&(dyn ::std::error::Error + 'static)> {
                match self {
                    #(#sources,)*
                }
            }
        }
    })
}

/// 具名字段按字段标识符绑定，供格式串内联捕获；元组字段绑定为 `_0`、`_1`，并把 `{0}` 改写成 `{_0}`。
fn bind_fields(name: &Ident, fields: &Fields, message: &LitStr) -> (TokenStream2, LitStr) {
    match fields {
        Fields::Unit => (quote!(Self::#name), message.clone()),
        Fields::Named(named) => {
            let idents = named.named.iter().filter_map(|field| field.ident.as_ref());
            (quote!(Self::#name { #(#idents,)* }), message.clone())
        }
        Fields::Unnamed(unnamed) => {
            let idents = (0..unnamed.unnamed.len()).map(|index| format_ident!("_{index}"));
            let text = LitStr::new(&positional_to_bound(&message.value()), message.span());
            (quote!(Self::#name( #(#idents,)* )), text)
        }
    }
}

pub(super) fn positional_to_bound(text: &str) -> String {
    let mut bound = String::with_capacity(text.len() + 4);
    let mut chars = text.chars().peekable();
    while let Some(current) = chars.next() {
        bound.push(current);
        if current != '{' {
            continue;
        }
        if let Some(escaped) = chars.next_if_eq(&'{') {
            bound.push(escaped);
        } else if chars.peek().is_some_and(char::is_ascii_digit) {
            bound.push('_');
        }
    }
    bound
}
