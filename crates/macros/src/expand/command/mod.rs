mod attrs;
mod doc;
mod range;
mod rules;
#[cfg(test)]
mod tests;

use crate::support::core_path;
use attrs::{Arg, ArgKind, Shape};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Field, Fields};

const DERIVE: &str = "#[derive(Command)]";

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(item as DeriveInput);
    let core = match core_path(DERIVE) {
        Ok(path) => path,
        Err(error) => return error,
    };
    match generate(&input, &core.private) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn generate(input: &DeriveInput, private: &TokenStream2) -> syn::Result<TokenStream2> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[derive(Command)] requires a non-generic struct; the command is built from command-line text, so every field type must be concrete",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(Command)] supports structs only; each named field is one command-line argument",
        ));
    };
    let fields: Vec<&Field> = match &data.fields {
        Fields::Named(named) => named.named.iter().collect(),
        Fields::Unit => Vec::new(),
        Fields::Unnamed(_) => {
            return Err(syn::Error::new_spanned(
                &data.fields,
                "#[derive(Command)] needs named fields or a unit struct; each field name becomes the argument name",
            ))
        }
    };
    let settings = attrs::container(input)?;
    let path = rules::command_path(&settings.name)?;
    let args = fields
        .into_iter()
        .map(attrs::arg)
        .collect::<syn::Result<Vec<_>>>()?;
    rules::check_args(&args, settings.destructive)?;

    let ident = &input.ident;
    let (doc_about, doc_long_about) = doc::split_doc(&doc::doc_lines(&input.attrs));
    let about = settings.about.map_or(doc_about, |about| about.value());
    let long_about = settings
        .long_about
        .map_or(doc_long_about, |long_about| long_about.value());
    let specs = args
        .iter()
        .enumerate()
        .map(|(index, arg)| spec(index, arg, private));
    let range_checks = args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| range_check(index, arg, private));
    // 不经 clap 直接调用 `parse` 的调用方也受范围约束。
    let range_guards = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| arg.range.is_some())
        .map(|(index, arg)| {
            let (check, name) = (range_check_ident(index), &arg.name);
            quote! {
                for __kxed_value in __kxed_args.raw(#name) {
                    #check(__kxed_value).map_err(|__kxed_reason| {
                        #private::command::ArgError::invalid(#name, __kxed_value, __kxed_reason)
                    })?;
                }
            }
        });
    let inits = args.iter().map(init);
    let construct = match data.fields {
        Fields::Unit => quote!(#ident),
        _ => quote!(#ident { #(#inits),* }),
    };
    let tier = if settings.offline {
        quote!(Offline)
    } else {
        quote!(Boot)
    };
    let destructive = settings.destructive;
    let owners = settings
        .owners
        .iter()
        .map(|owner| quote_spanned!(owner.span()=> #private::command::owner_of::<#owner>));
    let run = quote_spanned!(ident.span()=> #private::command::erased_run::<#ident>);
    let source = ident.unraw().to_string();
    Ok(quote! {
        const _: () = {
            fn __kxed_parse(
                __kxed_args: &#private::command::ParsedArgs,
            ) -> ::core::result::Result<
                ::std::boxed::Box<dyn ::core::any::Any + ::core::marker::Send>,
                #private::command::ArgError,
            > {
                let _ = __kxed_args;
                #(#range_guards)*
                ::core::result::Result::Ok(::std::boxed::Box::new(#construct))
            }

            #(#range_checks)*

            #private::__inventory::submit! {
                #private::command::CommandDecl {
                    path: &[#(#path),*],
                    about: #about,
                    long_about: #long_about,
                    args: &[#(#specs),*],
                    tier: #private::command::CommandTier::#tier,
                    destructive: #destructive,
                    owners: &[#(#owners),*],
                    source: ::core::concat!(::core::module_path!(), "::", #source),
                    parse: __kxed_parse,
                    run: #run,
                }
            }
        };
    })
}

fn range_check_ident(index: usize) -> syn::Ident {
    format_ident!("__kxed_range_{index}")
}

/// `ArgSpec::validate` 是函数指针，带范围的参数各生成一个具名函数。
fn range_check(index: usize, arg: &Arg<'_>, private: &TokenStream2) -> Option<TokenStream2> {
    let range = arg.range.as_ref()?;
    let (Shape::Single(ty) | Shape::Optional(ty) | Shape::Many(ty)) = arg.shape else {
        return None;
    };
    let ident = range_check_ident(index);
    let (expr, text) = (&range.expr, &range.text);
    Some(quote_spanned! {ty.span()=>
        fn #ident(__kxed_value: &str) -> ::core::result::Result<(), ::std::string::String> {
            #private::command::validate_in::<#ty, _>(__kxed_value, #expr, #text)
        }
    })
}

fn spec(index: usize, arg: &Arg<'_>, private: &TokenStream2) -> TokenStream2 {
    let name = &arg.name;
    let kind = match arg.kind {
        ArgKind::Positional => quote!(Positional),
        ArgKind::Value => quote!(Value),
        ArgKind::Flag => quote!(Flag),
    };
    let long = optional(arg.long.as_deref().map(|long| quote!(#long)));
    let short = optional(arg.short.map(|short| quote!(#short)));
    let help = &arg.help;
    let value_name = optional(arg.value_name.as_deref().map(|value| quote!(#value)));
    let required = arg.required;
    let multiple = matches!(arg.shape, Shape::Many(_));
    let default = optional(arg.default.as_deref().map(|value| quote!(#value)));
    let conflicts_with = &arg.conflicts_with;
    let requires = &arg.requires;
    let validate = match arg.shape {
        Shape::Flag => quote!(::core::option::Option::None),
        _ if arg.range.is_some() => {
            let check = range_check_ident(index);
            quote!(::core::option::Option::Some(#check))
        }
        Shape::Single(ty) | Shape::Optional(ty) | Shape::Many(ty) => quote_spanned! {ty.span()=>
            ::core::option::Option::Some(#private::command::validate_as::<#ty>)
        },
    };
    quote! {
        #private::command::ArgSpec {
            name: #name,
            kind: #private::command::ArgKind::#kind,
            long: #long,
            short: #short,
            help: #help,
            value_name: #value_name,
            required: #required,
            multiple: #multiple,
            default: #default,
            conflicts_with: &[#(#conflicts_with),*],
            requires: &[#(#requires),*],
            validate: #validate,
        }
    }
}

fn optional(value: Option<TokenStream2>) -> TokenStream2 {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

/// 缺省值已由 facade 按 `ArgSpec::default` 填进 `ParsedArgs`，所以带 default 的 `T` 字段同样按必填取值。
fn init(arg: &Arg<'_>) -> TokenStream2 {
    let ident = arg.ident;
    let name = &arg.name;
    match arg.shape {
        Shape::Flag => quote!(#ident: __kxed_args.flag(#name)),
        Shape::Single(ty) => quote!(#ident: __kxed_args.required::<#ty>(#name)?),
        Shape::Optional(ty) => quote!(#ident: __kxed_args.value::<#ty>(#name)?),
        Shape::Many(ty) => quote!(#ident: __kxed_args.values::<#ty>(#name)?),
    }
}
