mod app_err;
mod display;
mod parse;
mod side_effect;
#[cfg(test)]
mod tests;

use crate::support::core_path;
use parse::parse_variant;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, Ident, LitStr, Member, Type, Variant};

const ATTR: &str = "call_failure";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    NotExecuted,
    Indeterminate,
    Settled,
}

/// 变体自己声明的结局；`transparent` 把 code、分类、状态码与文案都交给唯一字段。
enum Outcome {
    Declared {
        code: LitStr,
        class: Class,
        executed: bool,
        /// 显式写的状态码；`not_executed` 没写时也是 503。
        status: Option<u16>,
        explicit_status: bool,
        message: Option<LitStr>,
        /// `.after_side_effect()?` 落到这个变体：生成 `From<SideEffectFailure>`。
        after_side_effect: Option<SideEffectShape>,
    },
    Transparent {
        member: Member,
        ty: Box<Type>,
        from: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SideEffectShape {
    /// 单元变体：原错误记日志后丢弃。
    Unit,
    /// 唯一字段是 `SideEffectFailure`，原错误随变体保留。
    Field,
}

type Outcomes<'a> = [(&'a Variant, Outcome)];

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(item as DeriveInput);
    let core = match core_path("#[derive(CallFailure)]") {
        Ok(path) => path.private,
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
                ..
            } => {
                let pattern = wildcard(&quote!(Self), name, &variant.fields);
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
    let (codes, classes, executions) = (
        match_self(&codes),
        match_self(&classes),
        match_self(&executions),
    );
    let conversion = app_err::generate(input, &outcomes, core, &predicates)?;
    let display = display::generate(input, &outcomes, &predicates)?;
    let side_effect = side_effect::generate(input, &outcomes, core)?;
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
        #conversion
        #display
        #side_effect
    })
}

fn match_self(arms: &[TokenStream2]) -> TokenStream2 {
    if arms.is_empty() {
        quote!(match *self {})
    } else {
        quote!(match self { #(#arms,)* })
    }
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

/// `owner` 在 `impl From<E> for AppErr` 里必须写枚举名：那里的 `Self` 是 `AppErr`。
fn wildcard(owner: &TokenStream2, name: &Ident, fields: &Fields) -> TokenStream2 {
    match fields {
        Fields::Unit => quote!(#owner::#name),
        Fields::Unnamed(_) => quote!(#owner::#name(..)),
        Fields::Named(_) => quote!(#owner::#name { .. }),
    }
}

fn class_tokens(class: Class, core: &TokenStream2) -> TokenStream2 {
    match class {
        Class::NotExecuted => quote!(#core::FailureClass::NotExecuted),
        Class::Indeterminate => quote!(#core::FailureClass::Indeterminate),
        Class::Settled => quote!(#core::FailureClass::Settled),
    }
}
