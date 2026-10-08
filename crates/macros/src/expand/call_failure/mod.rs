mod parse;
#[cfg(test)]
mod tests;

use crate::support::core_path;
use parse::parse_variant;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, Ident, LitStr, Member, Type};

const ATTR: &str = "call_failure";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    NotExecuted,
    Indeterminate,
    Settled,
}

/// 变体自己声明的结局；`transparent` 把三个方法交给唯一字段的 `CallFailure`。
enum Outcome {
    Declared {
        code: LitStr,
        class: Class,
        executed: bool,
    },
    Transparent {
        member: Member,
        ty: Box<Type>,
        from: bool,
    },
}

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(item as DeriveInput);
    let core = match core_path() {
        Ok(path) => path.tokens,
        Err(error) => return error,
    };
    match generate(&input, &core) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn generate(input: &DeriveInput, core: &TokenStream2) -> syn::Result<TokenStream2> {
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(CallFailure)] supports enums only; implement CallFailure by hand for a struct",
        ));
    };
    let outcomes = data
        .variants
        .iter()
        .map(|variant| Ok((variant, parse_variant(variant)?)))
        .collect::<syn::Result<Vec<_>>>()?;
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let mut predicates: Vec<TokenStream2> = where_clause
        .map(|clause| clause.predicates.iter().map(|p| quote!(#p)).collect())
        .unwrap_or_default();
    let mut codes = Vec::new();
    let mut classes = Vec::new();
    let mut executions = Vec::new();
    let mut froms = Vec::new();
    for (variant, outcome) in &outcomes {
        let name = &variant.ident;
        match outcome {
            Outcome::Declared {
                code,
                class,
                executed,
            } => {
                let pattern = wildcard(name, &variant.fields);
                let class = class_tokens(*class, core);
                codes.push(quote!(#pattern => #code));
                classes.push(quote!(#pattern => #class));
                executions.push(quote!(#pattern => #executed));
            }
            Outcome::Transparent { member, ty, from } => {
                let inner = format_ident!("__inner");
                let pattern = quote!(Self::#name { #member: #inner, .. });
                codes.push(quote!(#pattern => #core::CallFailure::code(#inner)));
                classes.push(quote!(#pattern => #core::CallFailure::class(#inner)));
                executions.push(quote!(#pattern => #core::CallFailure::may_have_executed(#inner)));
                if mentions_type_param(ty, &input.generics) {
                    predicates.push(quote!(#ty: #core::CallFailure));
                }
                if *from {
                    froms.push(quote! {
                        impl #impl_generics ::core::convert::From<#ty> for #ident #ty_generics #where_clause {
                            fn from(#inner: #ty) -> Self {
                                Self::#name { #member: #inner }
                            }
                        }
                    });
                }
            }
        }
    }
    let arms = |arms: &[TokenStream2]| {
        if arms.is_empty() {
            quote!(match *self {})
        } else {
            quote!(match self { #(#arms,)* })
        }
    };
    let (codes, classes, executions) = (arms(&codes), arms(&classes), arms(&executions));
    Ok(quote! {
        impl #impl_generics #core::CallFailure for #ident #ty_generics where #(#predicates,)* {
            fn code(&self) -> &'static str {
                #codes
            }

            fn class(&self) -> #core::FailureClass {
                #classes
            }

            fn may_have_executed(&self) -> bool {
                #executions
            }
        }

        #(#froms)*
    })
}

/// 具体类型的约束不必写：私有字段类型写进公开类型的 impl 约束会触发 `private_bounds`。
fn mentions_type_param(ty: &Type, generics: &syn::Generics) -> bool {
    fn walk(tokens: TokenStream2, params: &[&Ident]) -> bool {
        tokens.into_iter().any(|token| match token {
            proc_macro2::TokenTree::Ident(ident) => params.contains(&&ident),
            proc_macro2::TokenTree::Group(group) => walk(group.stream(), params),
            _ => false,
        })
    }
    let params: Vec<&Ident> = generics.type_params().map(|param| &param.ident).collect();
    !params.is_empty() && walk(quote!(#ty), &params)
}

fn wildcard(name: &Ident, fields: &Fields) -> TokenStream2 {
    match fields {
        Fields::Unit => quote!(Self::#name),
        Fields::Unnamed(_) => quote!(Self::#name(..)),
        Fields::Named(_) => quote!(Self::#name { .. }),
    }
}

fn class_tokens(class: Class, core: &TokenStream2) -> TokenStream2 {
    match class {
        Class::NotExecuted => quote!(#core::FailureClass::NotExecuted),
        Class::Indeterminate => quote!(#core::FailureClass::Indeterminate),
        Class::Settled => quote!(#core::FailureClass::Settled),
    }
}
