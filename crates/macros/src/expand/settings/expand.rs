//! `#[derive(SettingsGroup)]` 的解析与展开：组名与字段在编译期定下，Fly 设置页按 `FIELDS` 生成表单。

use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::meta::ParseNestedMeta;
use syn::{Attribute, Data, DeriveInput, Fields, GenericArgument, LitStr, PathArguments, Type};

const ATTRIBUTE: &str = "settings";
/// 组名是 `kxed_settings` 的主键，与该列宽度相同。
const MAX_NAME_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Bool,
    Integer,
    Float,
    Text,
}

pub(crate) struct Field {
    pub name: String,
    pub label: String,
    pub label_key: Option<String>,
    pub help: Option<String>,
    pub help_key: Option<String>,
    pub kind: Kind,
    pub optional: bool,
}

pub(crate) struct Group {
    pub name: String,
    pub label: String,
    pub label_key: Option<String>,
    pub fields: Vec<Field>,
}

pub(crate) fn expand(input: &DeriveInput, root: &TokenStream) -> syn::Result<TokenStream> {
    let group = parse(input)?;
    let ident = &input.ident;
    let (name, label) = (&group.name, &group.label);
    let label_key = match &group.label_key {
        Some(key) => quote!(::core::option::Option::Some(#key)),
        None => quote!(::core::option::Option::None),
    };
    let fields = group.fields.iter().map(|field| {
        let (name, label) = (&field.name, &field.label);
        let kind = match field.kind {
            Kind::Bool => quote!(Bool),
            Kind::Integer => quote!(Integer),
            Kind::Float => quote!(Float),
            Kind::Text => quote!(Text),
        };
        let mut built =
            quote!(#root::SettingsField::new(#name, #label, #root::SettingsFieldKind::#kind));
        if let Some(key) = &field.label_key {
            built = quote!(#built.label_key(#key));
        }
        if let Some(help) = &field.help {
            built = quote!(#built.help(#help));
        }
        if let Some(key) = &field.help_key {
            built = quote!(#built.help_key(#key));
        }
        if field.optional {
            built = quote!(#built.optional());
        }
        built
    });
    Ok(quote! {
        impl #root::SettingsGroup for #ident {
            const NAME: &'static str = #name;
            const LABEL: &'static str = #label;
            const LABEL_KEY: ::core::option::Option<&'static str> = #label_key;
            const FIELDS: &'static [#root::SettingsField] = &[#(#fields),*];
        }

        #root::__private::inventory::submit! {
            #root::__private::GroupRegistration {
                name: #name,
                type_name: ::core::any::type_name::<#ident>,
            }
        }
    })
}

pub(crate) fn parse(input: &DeriveInput) -> syn::Result<Group> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(&input.generics, "#[derive(SettingsGroup)] does not take generic parameters or where clauses: a settings group is one row named at compile time"));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(SettingsGroup)] needs a struct with named fields",
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(SettingsGroup)] needs a struct with named fields",
        ));
    };
    reject_renames(&input.attrs)?;
    let ident = input.ident.unraw().to_string();
    let mut name = None;
    let mut label = None;
    let mut label_key = None;
    for attr in settings_attrs(&input.attrs) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                set_once(&mut name, &meta)
            } else if meta.path.is_ident("label") {
                set_once(&mut label, &meta)
            } else if meta.path.is_ident("label_key") {
                set_once(&mut label_key, &meta)
            } else {
                Err(meta.error("unsupported #[settings] argument on the struct; expected name = \"..\", label = \"..\" or label_key = \"..\""))
            }
        })?;
    }
    exclusive(&label, &label_key, "label")?;
    let name = match name {
        Some(name) => checked_name(name.value(), &name)?,
        None => checked_name(snake(&ident), &input.ident)?,
    };
    let label = label.map_or_else(|| humanize(&snake(&ident)), |label| label.value());
    let label_key = label_key.map(|key| checked_key(&key)).transpose()?;
    let mut fields = Vec::new();
    for field in &named.named {
        reject_renames(&field.attrs)?;
        let Some(field_ident) = &field.ident else {
            continue;
        };
        let mut skip = false;
        let (mut field_label, mut field_label_key) = (None, None);
        let (mut help, mut help_key) = (None, None);
        for attr in settings_attrs(&field.attrs) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip") {
                    skip = true;
                    Ok(())
                } else if meta.path.is_ident("label") {
                    set_once(&mut field_label, &meta)
                } else if meta.path.is_ident("label_key") {
                    set_once(&mut field_label_key, &meta)
                } else if meta.path.is_ident("help") {
                    set_once(&mut help, &meta)
                } else if meta.path.is_ident("help_key") {
                    set_once(&mut help_key, &meta)
                } else {
                    Err(meta.error("unsupported #[settings] argument on a field; expected label = \"..\", label_key = \"..\", help = \"..\", help_key = \"..\" or skip"))
                }
            })?;
        }
        exclusive(&field_label, &field_label_key, "label")?;
        exclusive(&help, &help_key, "help")?;
        if skip {
            continue;
        }
        if let Some(attr) = serde_skip(&field.attrs) {
            return Err(syn::Error::new_spanned(attr, "a field serde skips is not stored, so the settings page could not save it; add #[settings(skip)] next to the serde skip"));
        }
        let field_name = field_ident.unraw().to_string();
        let Some((kind, optional)) = kind_of(&field.ty) else {
            return Err(syn::Error::new_spanned(&field.ty, "SettingsGroup fields on the settings page are bool, integers, f32, f64, String or Option of them; mark other fields #[settings(skip)]"));
        };
        fields.push(Field {
            label: field_label.map_or_else(|| humanize(&field_name), |label| label.value()),
            label_key: field_label_key.map(|key| checked_key(&key)).transpose()?,
            help: help.map(|help| help.value()),
            help_key: help_key.map(|key| checked_key(&key)).transpose()?,
            name: field_name,
            kind,
            optional,
        });
    }
    Ok(Group {
        name,
        label,
        label_key,
        fields,
    })
}

/// 字面文案与目录 key 只能给一个，两者都给时读者分不清设置页显示哪一个。
fn exclusive(text: &Option<LitStr>, key: &Option<LitStr>, what: &str) -> syn::Result<()> {
    match (text, key) {
        (Some(_), Some(key)) => Err(syn::Error::new_spanned(
            key,
            format!("give either {what} = \"..\" or {what}_key = \"..\", not both"),
        )),
        _ => Ok(()),
    }
}

/// Fluent 的 message id：字母开头，其后是字母、数字、`-` 与 `_`；不合规的 key 在目录里永远查不到。
fn checked_key(key: &LitStr) -> syn::Result<String> {
    let value = key.value();
    let mut bytes = value.bytes();
    let valid = bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    match valid {
        true => Ok(value),
        false => Err(syn::Error::new_spanned(
            key,
            "a message key starts with a letter and continues with letters, digits, `-` or `_`",
        )),
    }
}

fn settings_attrs(attrs: &[Attribute]) -> impl Iterator<Item = &Attribute> {
    attrs.iter().filter(|attr| attr.path().is_ident(ATTRIBUTE))
}

fn set_once(slot: &mut Option<LitStr>, meta: &ParseNestedMeta<'_>) -> syn::Result<()> {
    let value: LitStr = meta.value()?.parse()?;
    if slot.replace(value).is_some() {
        return Err(meta.error("this #[settings] argument is given twice"));
    }
    Ok(())
}

/// 设置页与存储都按字段名读写 JSON 键；serde 改名会让两者对不上，所以直接拒绝。
fn reject_renames(attrs: &[Attribute]) -> syn::Result<()> {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        let mut forbidden = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename")
                || meta.path.is_ident("rename_all")
                || meta.path.is_ident("rename_all_fields")
                || meta.path.is_ident("flatten")
            {
                forbidden = true;
            }
            skip_meta_value(&meta)
        });
        if forbidden {
            return Err(syn::Error::new_spanned(attr, "SettingsGroup stores fields under their Rust names; remove serde rename, rename_all and flatten"));
        }
    }
    Ok(())
}

/// `skip`、`skip_serializing`、`skip_deserializing` 与 `skip_serializing_if` 都会让存储里缺这个键或读不回保存的值。
fn serde_skip(attrs: &[Attribute]) -> Option<&Attribute> {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
        .find(|attr| {
            let mut skipped = false;
            let _ = attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip")
                    || meta.path.is_ident("skip_serializing")
                    || meta.path.is_ident("skip_deserializing")
                    || meta.path.is_ident("skip_serializing_if")
                {
                    skipped = true;
                }
                skip_meta_value(&meta)
            });
            skipped
        })
}

fn skip_meta_value(meta: &ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _: syn::Expr = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let content;
        syn::parenthesized!(content in meta.input);
        let _: TokenStream = content.parse()?;
    }
    Ok(())
}

fn checked_name(value: String, name: &impl quote::ToTokens) -> syn::Result<String> {
    let allowed = |byte: &u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.' | b'-')
    };
    if value.is_empty() || value.len() > MAX_NAME_BYTES || !value.as_bytes().iter().all(allowed) {
        return Err(syn::Error::new_spanned(name, format!("a settings group name is 1 to {MAX_NAME_BYTES} bytes of a-z, 0-9, `_`, `.` and `-`")));
    }
    Ok(value)
}

fn kind_of(ty: &Type) -> Option<(Kind, bool)> {
    let Type::Path(path) = ty else {
        return None;
    };
    let last = path.path.segments.last()?;
    if last.ident == "Option" {
        let PathArguments::AngleBracketed(angle) = &last.arguments else {
            return None;
        };
        let Some(GenericArgument::Type(inner)) = angle.args.first() else {
            return None;
        };
        let (kind, optional) = kind_of(inner)?;
        return (!optional).then_some((kind, true));
    }
    if !last.arguments.is_empty() {
        return None;
    }
    let kind = match last.ident.to_string().as_str() {
        "bool" => Kind::Bool,
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => {
            Kind::Integer
        }
        "f32" | "f64" => Kind::Float,
        "String" => Kind::Text,
        _ => return None,
    };
    Some((kind, false))
}

/// `BillingRules` -> `billing_rules`。
pub(crate) fn snake(ident: &str) -> String {
    let mut snake = String::with_capacity(ident.len() + 4);
    for (at, character) in ident.chars().enumerate() {
        if character.is_ascii_uppercase() {
            if at > 0 {
                snake.push('_');
            }
            snake.push(character.to_ascii_lowercase());
        } else {
            snake.push(character);
        }
    }
    snake
}

/// `trial_days` -> `Trial days`。
pub(crate) fn humanize(name: &str) -> String {
    let words = name
        .split('_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut characters = words.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}
