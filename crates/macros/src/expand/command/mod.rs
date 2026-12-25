mod attrs;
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
            ));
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
    let (doc_about, doc_long_about) =
        crate::support::doc::split_doc(&crate::support::doc::doc_lines(&input.attrs));
    let about = settings.about.map_or(doc_about, |about| about.value());
    let long_about = settings
        .long_about
        .map_or(doc_long_about, |long_about| long_about.value());
    let specs = args
        .iter()
        .enumerate()
        .map(|(index, arg)| spec(index, arg, private));
    let parsers = args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| parser(index, arg, private));
    // 不经 clap 直接调用 `parse` 的调用方也受「二选一必填」约束。
    let presence_guards = args
        .iter()
        .filter(|arg| !arg.required_unless.is_empty())
        .map(|arg| {
            let (name, others) = (&arg.name, &arg.required_unless);
            quote!(__kxed_args.require_unless(#name, &[#(#others),*])?;)
        });
    let longs = args.iter().filter_map(|arg| arg.long.as_deref());
    let shorts = args.iter().filter_map(|arg| arg.short);
    let inits = args.iter().enumerate().map(|(index, arg)| init(index, arg));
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
    let entry = quote_spanned!(ident.span()=> #private::command::erased_entry::<#ident>());
    let source = ident.unraw().to_string();
    Ok(quote! {
        const _: () = {
            fn __kxed_parse(
                __kxed_args: &#private::command::ParsedArgs,
            ) -> ::core::result::Result<
                #private::command::ParsedCommand,
                #private::command::ArgError,
            > {
                let _ = __kxed_args;
                #(#presence_guards)*
                ::core::result::Result::Ok(::std::boxed::Box::new(#construct))
            }

            #(#parsers)*

            const __KXED_ENTRY: #private::command::ErasedCommand = #entry;

            const _: () = #private::command::assert_names(
                &[#(#path),*],
                &[#(#longs),*],
                &[#(#shorts),*],
                #destructive,
            );

            #private::__inventory::submit! {
                #private::command::CommandRegistration {
                    path: &[#(#path),*],
                    about: #about,
                    long_about: #long_about,
                    args: &[#(#specs),*],
                    tier: #private::command::CommandTier::#tier,
                    destructive: #destructive,
                    owners: &[#(#owners),*],
                    source: ::core::concat!(::core::module_path!(), "::", #source),
                    parse: __kxed_parse,
                    check: __KXED_ENTRY.check,
                    target: __KXED_ENTRY.target,
                    run: __KXED_ENTRY.run,
                }
            }
        };
    })
}

fn parse_ident(index: usize) -> syn::Ident {
    format_ident!("__kxed_arg_{index}")
}

fn check_ident(index: usize) -> syn::Ident {
    format_ident!("__kxed_check_{index}")
}

/// 每个取值字段生成一对具名函数：解析（带范围时一并核对）与 `ArgSpec::validate` 要的函数指针。
/// 字段类型的 `CommandArg` 约束只在解析函数里出现一次，类型不满足时编译器只报一条。
fn parser(index: usize, arg: &Arg<'_>, private: &TokenStream2) -> Option<TokenStream2> {
    let (Shape::Single(ty) | Shape::Optional(ty) | Shape::Many(ty)) = arg.shape else {
        return None;
    };
    let (parse, check) = (parse_ident(index), check_ident(index));
    // 变量名取 call-site span：字段类型经 macro_rules 转发时，按类型 span 生成的局部名与函数参数不在同一卫生上下文。
    let value = format_ident!("__kxed_value");
    let parsed = quote_spanned! {ty.span()=>
        <#ty as #private::command::CommandArg>::parse_arg(#value)?
    };
    let in_range = arg.range.as_ref().map(|range| {
        let (expr, text) = (&range.expr, &range.text);
        quote!(#private::command::validate_in(&__kxed_parsed, #expr, #text)?;)
    });
    Some(quote! {
        fn #parse(__kxed_value: &str) -> ::core::result::Result<#ty, ::std::string::String> {
            let __kxed_parsed = #parsed;
            #in_range
            ::core::result::Result::Ok(__kxed_parsed)
        }

        fn #check(__kxed_value: &str) -> ::core::result::Result<(), ::std::string::String> {
            #parse(__kxed_value).map(|_| ())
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
    let required_unless = &arg.required_unless;
    let validate = match arg.shape {
        Shape::Flag => quote!(::core::option::Option::None),
        _ => {
            let check = check_ident(index);
            quote!(::core::option::Option::Some(#check))
        }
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
            required_unless: &[#(#required_unless),*],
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
fn init(index: usize, arg: &Arg<'_>) -> TokenStream2 {
    let ident = arg.ident;
    let name = &arg.name;
    let parse = parse_ident(index);
    match arg.shape {
        Shape::Flag => quote!(#ident: __kxed_args.has_flag(#name)),
        Shape::Single(_) => quote!(#ident: __kxed_args.required_with(#name, #parse)?),
        Shape::Optional(_) => quote!(#ident: __kxed_args.value_with(#name, #parse)?),
        Shape::Many(_) => quote!(#ident: __kxed_args.values_with(#name, #parse)?),
    }
}
