use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote, quote_spanned};
use syn::meta::ParseNestedMeta;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, LitStr, Path};

#[derive(Default)]
pub(super) struct FieldRules {
    pub skip: bool,
    pub dive: bool,
    pub rename: Option<String>,
    pub custom: Vec<Expr>,
    pub rules: Vec<Rule>,
}

pub(super) enum BoundRange {
    Min(Box<Expr>),
    Max(Box<Expr>),
    Between(Box<Expr>, Box<Expr>),
    Equal(Box<Expr>),
}

pub(super) enum PatternArg {
    Lit(LitStr),
    Expr(Box<Expr>),
}

pub(super) enum Rule {
    Length {
        mode: &'static str,
        range: BoundRange,
    },
    Range(BoundRange),
    Unit(&'static str),
    Ip(&'static str),
    Arg(&'static str, Box<Expr>),
    Matches(Path),
    Pattern(PatternArg),
}

pub(super) fn parse_field_attrs(attrs: &[Attribute]) -> syn::Result<FieldRules> {
    let mut out = FieldRules::default();
    let mut span_attr: Option<&Attribute> = None;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("garde")) {
        span_attr.get_or_insert(attr);
        attr.parse_nested_meta(|meta| parse_one_rule(&mut out, &meta))?;
    }
    let active = !out.rules.is_empty() || out.dive || !out.custom.is_empty();
    if out.skip && (active || out.rename.is_some()) {
        return Err(syn::Error::new_spanned(
            span_attr.expect("garde attribute"),
            "`#[garde(skip)]` cannot be combined with validation rules, `dive`, `custom`, or `rename`",
        ));
    }
    if out.rename.is_some() && !active {
        return Err(syn::Error::new_spanned(
            span_attr.expect("garde attribute"),
            "`#[garde(rename = ..)]` has no effect without at least one validation rule, `dive`, or `custom`",
        ));
    }
    Ok(out)
}

fn set_once<T>(
    slot: &mut Option<T>,
    value: T,
    meta: &ParseNestedMeta<'_>,
    name: &str,
) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("duplicate `{name}` in #[garde(..)]")));
    }
    *slot = Some(value);
    Ok(())
}

fn parse_one_rule(out: &mut FieldRules, meta: &ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.path.is_ident("skip") {
        out.skip = true;
    } else if meta.path.is_ident("dive") {
        out.dive = true;
    } else if meta.path.is_ident("rename") {
        let value: LitStr = meta.value()?.parse()?;
        set_once(&mut out.rename, value.value(), meta, "rename")?;
    } else if meta.path.is_ident("custom") {
        let content;
        syn::parenthesized!(content in meta.input);
        out.custom.push(content.parse()?);
    } else if meta.path.is_ident("length") {
        out.rules.push(parse_length(meta)?);
    } else if meta.path.is_ident("range") {
        out.rules.push(Rule::Range(parse_bounds(meta)?));
    } else if let Some(unit) = [
        "ascii",
        "alphanumeric",
        "email",
        "url",
        "credit_card",
        "phone_number",
        "required",
    ]
    .into_iter()
    .find(|name| meta.path.is_ident(name))
    {
        out.rules.push(Rule::Unit(unit));
    } else if meta.path.is_ident("ip") {
        out.rules.push(Rule::Ip("Any"));
    } else if meta.path.is_ident("ipv4") {
        out.rules.push(Rule::Ip("V4"));
    } else if meta.path.is_ident("ipv6") {
        out.rules.push(Rule::Ip("V6"));
    } else if let Some(arg_rule) = ["contains", "prefix", "suffix"]
        .into_iter()
        .find(|name| meta.path.is_ident(name))
    {
        let content;
        syn::parenthesized!(content in meta.input);
        out.rules
            .push(Rule::Arg(arg_rule, Box::new(content.parse()?)));
    } else if meta.path.is_ident("matches") {
        let content;
        syn::parenthesized!(content in meta.input);
        out.rules.push(Rule::Matches(content.parse()?));
    } else if meta.path.is_ident("pattern") {
        let content;
        syn::parenthesized!(content in meta.input);
        let arg = if content.peek(LitStr) {
            PatternArg::Lit(content.parse()?)
        } else {
            PatternArg::Expr(Box::new(content.parse()?))
        };
        out.rules.push(Rule::Pattern(arg));
    } else {
        return Err(meta.error(
            "unsupported #[garde(..)] rule in kxed::prelude::Validate; add `garde` to Cargo.toml and use #[derive(garde::Validate)] for inner/context rules",
        ));
    }
    Ok(())
}

fn parse_length(meta: &ParseNestedMeta<'_>) -> syn::Result<Rule> {
    let mut mode: Option<&'static str> = None;
    let mut min = None;
    let mut max = None;
    let mut equal = None;
    meta.parse_nested_meta(|inner| {
        if let Some(found) = ["simple", "bytes", "chars", "graphemes", "utf16"]
            .into_iter()
            .find(|name| inner.path.is_ident(name))
        {
            set_once(&mut mode, found, &inner, "length mode")?;
        } else if inner.path.is_ident("min") {
            set_once(&mut min, inner.value()?.parse()?, &inner, "min")?;
        } else if inner.path.is_ident("max") {
            set_once(&mut max, inner.value()?.parse()?, &inner, "max")?;
        } else if inner.path.is_ident("equal") {
            set_once(&mut equal, inner.value()?.parse()?, &inner, "equal")?;
        } else {
            return Err(inner.error(
                "expected length mode (simple, bytes, chars, graphemes, utf16) or min/max/equal",
            ));
        }
        Ok(())
    })?;
    let range = finish_bounds(min, max, equal, meta)?;
    Ok(Rule::Length {
        mode: mode.unwrap_or("simple"),
        range,
    })
}

fn parse_bounds(meta: &ParseNestedMeta<'_>) -> syn::Result<BoundRange> {
    let mut min = None;
    let mut max = None;
    let mut equal = None;
    meta.parse_nested_meta(|inner| {
        if inner.path.is_ident("min") {
            set_once(&mut min, inner.value()?.parse()?, &inner, "min")?;
        } else if inner.path.is_ident("max") {
            set_once(&mut max, inner.value()?.parse()?, &inner, "max")?;
        } else if inner.path.is_ident("equal") {
            set_once(&mut equal, inner.value()?.parse()?, &inner, "equal")?;
        } else {
            return Err(inner.error("expected min = .., max = .., or equal = .."));
        }
        Ok(())
    })?;
    finish_bounds(min, max, equal, meta)
}

fn finish_bounds(
    min: Option<Expr>,
    max: Option<Expr>,
    equal: Option<Expr>,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<BoundRange> {
    match (min, max, equal) {
        (None, None, Some(eq)) => Ok(BoundRange::Equal(Box::new(eq))),
        (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            Err(meta.error("`equal` cannot be combined with `min` or `max`"))
        }
        (Some(lo), Some(hi), None) => Ok(BoundRange::Between(Box::new(lo), Box::new(hi))),
        (Some(lo), None, None) => Ok(BoundRange::Min(Box::new(lo))),
        (None, Some(hi), None) => Ok(BoundRange::Max(Box::new(hi))),
        (None, None, None) => Err(meta.error("specify at least one of `min`, `max`, or `equal`")),
    }
}

pub(super) fn emit_rule(garde: &Tokens, rule: &Rule) -> Tokens {
    let rules = quote!(#garde::rules);
    let (apply, args) = match rule {
        Rule::Length { mode, range } => {
            let mode = format_ident!("{mode}");
            let args = match range {
                BoundRange::Min(lo) => quote!((#lo, ::core::primitive::usize::MAX)),
                BoundRange::Max(hi) => quote!((0usize, #hi)),
                BoundRange::Between(lo, hi) => quote!((#lo, #hi)),
                BoundRange::Equal(eq) => quote!((#eq, #eq)),
            };
            (quote!(#rules::length::#mode::apply), args)
        }
        Rule::Range(range) => {
            let args = match range {
                BoundRange::Min(lo) => {
                    quote!((::core::option::Option::Some(#lo), ::core::option::Option::None))
                }
                BoundRange::Max(hi) => {
                    quote!((::core::option::Option::None, ::core::option::Option::Some(#hi)))
                }
                BoundRange::Between(lo, hi) => {
                    quote!((::core::option::Option::Some(#lo), ::core::option::Option::Some(#hi)))
                }
                BoundRange::Equal(eq) => {
                    quote!((::core::option::Option::Some(#eq), ::core::option::Option::Some(#eq)))
                }
            };
            (quote!(#rules::range::apply), args)
        }
        Rule::Unit(name) => {
            let name = format_ident!("{name}");
            (quote!(#rules::#name::apply), quote!(()))
        }
        Rule::Ip(kind) => {
            let kind = format_ident!("{kind}");
            (
                quote!(#rules::ip::apply),
                quote!((#rules::ip::IpKind::#kind,)),
            )
        }
        Rule::Arg(name, expr) => {
            let name = format_ident!("{name}");
            let args = quote_spanned!(expr.span() => (&#expr,));
            (quote!(#rules::#name::apply), args)
        }
        Rule::Matches(other) => (
            quote!(#rules::matches::apply),
            quote!((::core::stringify!(#other), &self.#other)),
        ),
        Rule::Pattern(PatternArg::Expr(expr)) => {
            let args = quote_spanned!(expr.span() => (&#expr,));
            (quote!(#rules::pattern::apply), args)
        }
        Rule::Pattern(PatternArg::Lit(lit)) => {
            let args = quote!({
                static __PATTERN: #rules::pattern::regex::StaticPattern =
                    #rules::pattern::regex::init_pattern!(#lit);
                (&__PATTERN,)
            });
            (quote!(#rules::pattern::apply), args)
        }
    };
    quote! {
        if let ::core::result::Result::Err(__err) = (#apply)(__binding, #args) {
            __kxed_report.append(__kxed_path(), __err);
        }
    }
}
