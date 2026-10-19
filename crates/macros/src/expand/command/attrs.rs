use super::doc::{doc_lines, split_doc};
use super::range::{self, Range};
use super::rules::kebab;
use crate::support::{set_flag_once, set_once};
use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{
    DeriveInput, Expr, Field, GenericArgument, Ident, Lit, LitChar, LitStr, PathArguments, Token,
    Type, UnOp,
};

const COMMAND: &str = "command";
const ARG: &str = "arg";

pub(super) struct Container {
    pub(super) name: LitStr,
    pub(super) about: Option<LitStr>,
    pub(super) long_about: Option<LitStr>,
    pub(super) offline: bool,
    pub(super) destructive: bool,
    pub(super) owners: Vec<Type>,
}

pub(super) fn container(input: &DeriveInput) -> syn::Result<Container> {
    let mut name: Option<LitStr> = None;
    let mut about: Option<LitStr> = None;
    let mut long_about: Option<LitStr> = None;
    let mut offline = None;
    let mut destructive = None;
    let mut owners = Vec::new();
    for attr in input
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident(COMMAND))
    {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                let value: LitStr = meta.value()?.parse()?;
                set_once(COMMAND, &mut name, value, &meta)
            } else if meta.path.is_ident("about") {
                let value: LitStr = meta.value()?.parse()?;
                set_once(COMMAND, &mut about, value, &meta)
            } else if meta.path.is_ident("long_about") {
                let value: LitStr = meta.value()?.parse()?;
                set_once(COMMAND, &mut long_about, value, &meta)
            } else if meta.path.is_ident("offline") {
                set_flag_once(COMMAND, &mut offline, (), &meta)
            } else if meta.path.is_ident("destructive") {
                set_flag_once(COMMAND, &mut destructive, (), &meta)
            } else if meta.path.is_ident("owners") {
                let value = meta.value()?;
                let content;
                syn::bracketed!(content in value);
                owners.extend(Punctuated::<Type, Token![,]>::parse_terminated(&content)?);
                Ok(())
            } else if meta.path.is_ident("plugin") {
                Err(meta.error("#[command] takes owners = [PluginType] like #[config]; rewrite plugin = P as owners = [P] and list every owner in one list"))
            } else {
                Err(meta.error("unsupported #[command] argument; expected name = \"..\", about = \"..\", long_about = \"..\", offline, destructive or owners = [PluginType]"))
            }
        })?;
    }
    let Some(name) = name else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(Command)] needs the command path: #[command(name = \"orders retry\")]",
        ));
    };
    Ok(Container {
        name,
        about,
        long_about,
        offline: offline.is_some(),
        destructive: destructive.is_some(),
        owners,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArgKind {
    Positional,
    Value,
    Flag,
}

/// 字段类型决定取值方式：`bool` 是 flag，`Option<T>` 可省略，`Vec<T>` 可重复，其余 `T` 必填。
pub(super) enum Shape<'a> {
    Flag,
    Single(&'a Type),
    Optional(&'a Type),
    Many(&'a Type),
}

pub(super) struct Arg<'a> {
    pub(super) ident: &'a Ident,
    pub(super) name: String,
    pub(super) span: Span,
    pub(super) shape: Shape<'a>,
    pub(super) kind: ArgKind,
    pub(super) long: Option<String>,
    pub(super) short: Option<char>,
    pub(super) help: String,
    pub(super) value_name: Option<String>,
    pub(super) required: bool,
    pub(super) default: Option<String>,
    pub(super) range: Option<Range>,
    pub(super) conflicts_with: Vec<LitStr>,
    pub(super) requires: Vec<LitStr>,
    pub(super) required_unless: Vec<LitStr>,
}

#[derive(Default)]
struct ArgAttr {
    long: Option<Option<LitStr>>,
    short: Option<Option<LitChar>>,
    default: Option<String>,
    help: Option<LitStr>,
    range: Option<Range>,
    value_name: Option<LitStr>,
    required: Option<()>,
    conflicts_with: Vec<LitStr>,
    requires: Vec<LitStr>,
    required_unless: Vec<LitStr>,
}

pub(super) fn arg(field: &Field) -> syn::Result<Arg<'_>> {
    let ident = field
        .ident
        .as_ref()
        .expect("named fields checked by the caller");
    let name = ident.unraw().to_string();
    let span = ident.span();
    let attr = arg_attr(field)?;
    let shape = shape(&field.ty);
    check_shape(&shape, &attr, &name, span)?;
    let kind = match shape {
        Shape::Flag => ArgKind::Flag,
        _ if attr.long.is_some() || attr.short.is_some() => ArgKind::Value,
        _ => ArgKind::Positional,
    };
    let long = match (kind, &attr.long) {
        (ArgKind::Positional, _) => None,
        (_, Some(Some(long))) => Some(long.value()),
        _ => Some(kebab(&name)),
    };
    let short = match &attr.short {
        None => None,
        Some(Some(short)) => Some(short.value()),
        Some(None) => long.as_deref().and_then(|long| long.chars().next()),
    };
    let required = match shape {
        Shape::Flag | Shape::Optional(_) => false,
        Shape::Many(_) => attr.required.is_some(),
        Shape::Single(_) => attr.default.is_none(),
    };
    let help = match &attr.help {
        Some(help) => help.value(),
        None => split_doc(&doc_lines(&field.attrs)).0,
    };
    let help = match &attr.range {
        Some(range) => format!("{help} [range: {}]", range.text)
            .trim_start()
            .to_owned(),
        None => help,
    };
    Ok(Arg {
        ident,
        name,
        span,
        shape,
        kind,
        long,
        short,
        help,
        value_name: attr.value_name.map(|value| value.value()),
        required,
        default: attr.default,
        range: attr.range,
        conflicts_with: attr.conflicts_with,
        requires: attr.requires,
        required_unless: attr.required_unless,
    })
}

fn arg_attr(field: &Field) -> syn::Result<ArgAttr> {
    let mut parsed = ArgAttr::default();
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident(ARG)) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("long") {
                if meta.input.peek(Token![=]) {
                    let value: LitStr = meta.value()?.parse()?;
                    set_once(ARG, &mut parsed.long, Some(value), &meta)
                } else {
                    set_flag_once(ARG, &mut parsed.long, None, &meta)
                }
            } else if meta.path.is_ident("short") {
                if meta.input.peek(Token![=]) {
                    let value: LitChar = meta.value()?.parse()?;
                    set_once(ARG, &mut parsed.short, Some(value), &meta)
                } else {
                    set_flag_once(ARG, &mut parsed.short, None, &meta)
                }
            } else if meta.path.is_ident("default") {
                let value: Expr = meta.value()?.parse()?;
                set_once(ARG, &mut parsed.default, default_text(&value)?, &meta)
            } else if meta.path.is_ident("help") {
                let value: LitStr = meta.value()?.parse()?;
                set_once(ARG, &mut parsed.help, value, &meta)
            } else if meta.path.is_ident("range") {
                let value = range::parse(meta.value()?.parse()?)?;
                set_once(ARG, &mut parsed.range, value, &meta)
            } else if meta.path.is_ident("value_name") {
                let value: LitStr = meta.value()?.parse()?;
                set_once(ARG, &mut parsed.value_name, value, &meta)
            } else if meta.path.is_ident("required") {
                set_flag_once(ARG, &mut parsed.required, (), &meta)
            } else if meta.path.is_ident("conflicts_with") {
                parsed.conflicts_with.push(meta.value()?.parse()?);
                Ok(())
            } else if meta.path.is_ident("requires") {
                parsed.requires.push(meta.value()?.parse()?);
                Ok(())
            } else if meta.path.is_ident("required_unless") {
                parsed.required_unless.push(meta.value()?.parse()?);
                Ok(())
            } else {
                Err(meta.error("unsupported #[arg] argument; expected long, short, default = .., range = 1..=N, help = \"..\", value_name = \"..\", required, conflicts_with = \"field\", requires = \"field\" or required_unless = \"field\""))
            }
        })?;
    }
    Ok(parsed)
}

fn check_shape(shape: &Shape<'_>, attr: &ArgAttr, name: &str, span: Span) -> syn::Result<()> {
    let message = match shape {
        Shape::Flag
            if attr.default.is_some()
                || attr.range.is_some()
                || attr.value_name.is_some()
                || attr.required.is_some() =>
        {
            format!("bool field `{name}` is a flag that is false unless given; remove default, range, value_name and required")
        }
        Shape::Optional(_) if attr.default.is_some() => {
            format!("Option field `{name}` with a default always has a value; change the type to the inner `T`")
        }
        Shape::Optional(_) if attr.required.is_some() => {
            format!("Option field `{name}` cannot be required; change the type to the inner `T`")
        }
        Shape::Many(_) if attr.default.is_some() => {
            format!("Vec field `{name}` takes no default; an absent argument is an empty Vec")
        }
        Shape::Flag | Shape::Single(_) if !attr.required_unless.is_empty() => {
            format!("required_unless on `{name}` needs an Option or Vec field: the argument may be left out when the other one is given")
        }
        _ if attr.required.is_some() && !attr.required_unless.is_empty() => {
            format!("field `{name}` is both required and required_unless; keep one of them")
        }
        _ => return Ok(()),
    };
    Err(syn::Error::new(span, message))
}

fn shape(ty: &Type) -> Shape<'_> {
    if let Type::Path(path) = ty {
        if path.qself.is_none() {
            if path.path.is_ident("bool") {
                return Shape::Flag;
            }
            if let Some(last) = path.path.segments.last() {
                if let Some(inner) = single_type_argument(&last.arguments) {
                    if last.ident == "Option" {
                        return Shape::Optional(inner);
                    }
                    if last.ident == "Vec" {
                        return Shape::Many(inner);
                    }
                }
            }
        }
    }
    Shape::Single(ty)
}

fn single_type_argument(arguments: &PathArguments) -> Option<&Type> {
    let PathArguments::AngleBracketed(angle) = arguments else {
        return None;
    };
    let mut args = angle.args.iter();
    match (args.next(), args.next()) {
        (Some(GenericArgument::Type(ty)), None) => Some(ty),
        _ => None,
    }
}

/// 缺省值交给 clap 当作命令行文本，所以只收字面量：字符串去掉引号，数字取十进制文本。
pub(super) fn default_text(value: &Expr) -> syn::Result<String> {
    let text = match value {
        Expr::Lit(literal) => literal_text(&literal.lit),
        Expr::Unary(unary) if matches!(unary.op, UnOp::Neg(_)) => match &*unary.expr {
            Expr::Lit(literal) if matches!(literal.lit, Lit::Int(_) | Lit::Float(_)) => {
                literal_text(&literal.lit).map(|digits| format!("-{digits}"))
            }
            _ => None,
        },
        _ => None,
    };
    text.ok_or_else(|| {
        syn::Error::new_spanned(
            value,
            "#[arg] default takes a literal such as default = 64 or default = \"text\"",
        )
    })
}

fn literal_text(literal: &Lit) -> Option<String> {
    match literal {
        Lit::Str(text) => Some(text.value()),
        Lit::Int(number) => Some(number.base10_digits().to_owned()),
        Lit::Float(number) => Some(number.base10_digits().to_owned()),
        Lit::Bool(flag) => Some(flag.value().to_string()),
        Lit::Char(character) => Some(character.value().to_string()),
        _ => None,
    }
}
