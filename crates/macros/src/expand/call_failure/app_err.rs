use super::{mentions_type_param, wildcard, Outcome, Outcomes};
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::DeriveInput;

/// 任一变体写了 `status` 才生成 `From<E> for AppErr`，没写的枚举可以继续手写转换而不冲突。
/// 声明变体经 `call_failure_error_of` 保留分类与 `may_have_executed`；`transparent` 变体用字段自己的转换。
pub(super) fn generate(
    input: &DeriveInput,
    outcomes: &Outcomes<'_>,
    core: &TokenStream2,
    predicates: &[TokenStream2],
) -> syn::Result<TokenStream2> {
    let requested = outcomes.iter().any(|(_, outcome)| {
        matches!(
            outcome,
            Outcome::Declared {
                explicit_status: true,
                ..
            }
        )
    });
    if !requested {
        return Ok(TokenStream2::new());
    }
    let ident = &input.ident;
    let owner = quote!(#ident);
    let (impl_generics, ty_generics, _) = input.generics.split_for_impl();
    let mut predicates = predicates.to_vec();
    let mut arms = Vec::new();
    for (variant, outcome) in outcomes {
        let name = &variant.ident;
        match outcome {
            Outcome::Declared {
                status: Some(status),
                ..
            } => {
                let pattern = wildcard(&owner, name, &variant.fields);
                arms.push(quote! {
                    __failure @ #pattern => #core::AppErr::__from_derived_failure(&__failure, #status)
                });
            }
            Outcome::Declared { status: None, .. } => {
                return Err(syn::Error::new_spanned(
                    name,
                    "another variant declares status, so every settled or indeterminate variant needs status = .. to convert into AppErr",
                ));
            }
            Outcome::Transparent { member, ty, .. } => {
                if mentions_type_param(ty, &input.generics) {
                    predicates.push(quote!(#core::AppErr: ::core::convert::From<#ty>));
                }
                arms.push(quote! {
                    #owner::#name { #member: __inner, .. } => ::core::convert::From::from(__inner)
                });
            }
        }
    }
    Ok(quote! {
        impl #impl_generics ::core::convert::From<#ident #ty_generics> for #core::AppErr where #(#predicates,)* {
            fn from(__error: #ident #ty_generics) -> Self {
                match __error {
                    #(#arms,)*
                }
            }
        }
    })
}
