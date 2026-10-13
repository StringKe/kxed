use super::{Outcome, Outcomes, SideEffectShape};
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::DeriveInput;

/// 标了 `after_side_effect` 的变体生成 `From<SideEffectFailure>`，`.after_side_effect()?` 因此与 `AppErr` handler 同一种写法。
/// 两个变体都标时 `?` 不知道落到哪一个，所以每个枚举至多一个。
pub(super) fn generate(
    input: &DeriveInput,
    outcomes: &Outcomes<'_>,
    core: &TokenStream2,
) -> syn::Result<TokenStream2> {
    let mut marked = outcomes
        .iter()
        .filter_map(|(variant, outcome)| match outcome {
            Outcome::Declared {
                after_side_effect: Some(shape),
                ..
            } => Some((*variant, *shape)),
            _ => None,
        });
    let Some((variant, shape)) = marked.next() else {
        return Ok(TokenStream2::new());
    };
    if let Some((extra, _)) = marked.next() {
        return Err(syn::Error::new_spanned(
            &extra.ident,
            "only one variant can take after_side_effect; `?` on .after_side_effect() needs a single target",
        ));
    }
    let ident = &input.ident;
    let name = &variant.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let body = match shape {
        SideEffectShape::Unit => quote! {
            __failure.__discard();
            Self::#name
        },
        SideEffectShape::Field => quote!(Self::#name(__failure)),
    };
    Ok(quote! {
        impl #impl_generics ::core::convert::From<#core::SideEffectFailure> for #ident #ty_generics #where_clause {
            fn from(__failure: #core::SideEffectFailure) -> Self {
                #body
            }
        }
    })
}
