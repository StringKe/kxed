//! 解析 `#[derive(RollupKey)]`、`#[derive(RollupSlice)]` 与 `#[derive(RollupMeasures)]` 的结构体与字段属性。

use std::collections::BTreeSet;
use syn::{
    Attribute, Data, DeriveInput, Expr, Fields, GenericArgument, Ident, LitStr, Path,
    PathArguments, Type,
};

const ATTRIBUTE: &str = "rollup";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeriveKind {
    Key,
    Slice,
    Measures,
}

impl DeriveKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Key => "#[derive(RollupKey)]",
            Self::Slice => "#[derive(RollupSlice)]",
            Self::Measures => "#[derive(RollupMeasures)]",
        }
    }
}

pub(crate) struct ParsedStruct {
    pub ident: Ident,
    pub entity: Path,
    pub fields: Vec<ParsedField>,
}

pub(crate) struct ParsedField {
    pub ident: Ident,
    pub column: Ident,
    pub optional: bool,
    pub is_day: bool,
    pub default_expr: Option<Expr>,
}

pub(crate) fn parse(input: &DeriveInput, kind: DeriveKind) -> syn::Result<ParsedStruct> {
    let label = kind.label();
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            format!("{label} does not support generic parameters"),
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("{label} requires a struct with named fields"),
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("{label} requires a struct with named fields"),
        ));
    };
    if named.named.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("{label} requires at least one named field"),
        ));
    }
    let entity = parse_struct_entity(&input.attrs, &input.ident, label)?;
    let mut fields = Vec::with_capacity(named.named.len());
    let mut seen_columns = BTreeSet::new();
    let mut seen_day = false;
    for field in &named.named {
        let Some(field_ident) = &field.ident else {
            continue;
        };
        let parsed = parse_field(field_ident, &field.ty, &field.attrs, kind)?;
        let column_name = parsed.column.to_string();
        if !seen_columns.insert(column_name.clone()) {
            return Err(syn::Error::new_spanned(
                &parsed.column,
                format!(
                    "duplicate #[rollup(column = \"{column_name}\")] on {}",
                    input.ident
                ),
            ));
        }
        if parsed.is_day {
            if seen_day {
                return Err(syn::Error::new_spanned(
                    field_ident,
                    "#[derive(RollupSlice)] allows at most one #[rollup(day)] field",
                ));
            }
            seen_day = true;
        }
        fields.push(parsed);
    }
    Ok(ParsedStruct {
        ident: input.ident.clone(),
        entity,
        fields,
    })
}

fn parse_struct_entity(attrs: &[Attribute], ident: &Ident, label: &str) -> syn::Result<Path> {
    let mut entity: Option<Path> = None;
    for attr in rollup_attrs(attrs) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("entity") {
                let path: Path = meta.value()?.parse()?;
                if entity.replace(path).is_some() {
                    return Err(meta.error("duplicate #[rollup(entity = ..)] attribute"));
                }
                Ok(())
            } else {
                Err(meta.error(
                    "unsupported #[rollup] argument on struct; expected entity = path::Entity",
                ))
            }
        })?;
    }
    entity.ok_or_else(|| {
        syn::Error::new_spanned(
            ident,
            format!("{label} requires #[rollup(entity = path::Entity)] on the struct"),
        )
    })
}

fn parse_field(
    ident: &Ident,
    ty: &Type,
    attrs: &[Attribute],
    kind: DeriveKind,
) -> syn::Result<ParsedField> {
    let label = kind.label();
    let mut column: Option<Ident> = None;
    let mut is_day = false;
    let mut default_expr: Option<Expr> = None;
    for attr in rollup_attrs(attrs) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("column") {
                let lit: LitStr = meta.value()?.parse()?;
                let variant = parse_column_variant(&lit)?;
                if column.replace(variant).is_some() {
                    return Err(meta.error("duplicate #[rollup(column = ..)] on field"));
                }
                Ok(())
            } else if meta.path.is_ident("day") {
                if kind != DeriveKind::Slice {
                    return Err(
                        meta.error("#[rollup(day)] is only supported on #[derive(RollupSlice)]")
                    );
                }
                if meta.input.peek(syn::Token![=]) {
                    return Err(meta.error("#[rollup(day)] is a flag and takes no value"));
                }
                if is_day {
                    return Err(meta.error("duplicate #[rollup(day)] on field"));
                }
                is_day = true;
                Ok(())
            } else if meta.path.is_ident("default") {
                if kind != DeriveKind::Measures {
                    return Err(meta.error(
                        "#[rollup(default = ..)] is only supported on #[derive(RollupMeasures)]",
                    ));
                }
                let expr: Expr = meta.value()?.parse()?;
                if default_expr.replace(expr).is_some() {
                    return Err(meta.error("duplicate #[rollup(default = ..)] on field"));
                }
                Ok(())
            } else {
                let expected = match kind {
                    DeriveKind::Key => "column = \"Variant\"",
                    DeriveKind::Slice => "column = \"Variant\" or day",
                    DeriveKind::Measures => "column = \"Variant\" or default = <expr>",
                };
                Err(meta.error(format!(
                    "unsupported #[rollup] argument on field; expected {expected}"
                )))
            }
        })?;
    }
    let column = column.ok_or_else(|| {
        syn::Error::new_spanned(
            ident,
            format!("{label} requires #[rollup(column = \"Variant\")] on field `{ident}`"),
        )
    })?;
    Ok(ParsedField {
        ident: ident.clone(),
        column,
        optional: is_option_type(ty),
        is_day,
        default_expr,
    })
}

fn parse_column_variant(lit: &LitStr) -> syn::Result<Ident> {
    let raw = lit.value();
    if raw.is_empty() {
        return Err(syn::Error::new_spanned(
            lit,
            "#[rollup(column = \"..\")] must name a non-empty Entity::Column variant",
        ));
    }
    syn::parse_str::<Ident>(&raw).map_err(|_| {
        syn::Error::new_spanned(
            lit,
            format!("`{raw}` is not a valid SeaORM Entity::Column variant identifier"),
        )
    })
}

fn rollup_attrs(attrs: &[Attribute]) -> impl Iterator<Item = &Attribute> {
    attrs.iter().filter(|attr| attr.path().is_ident(ATTRIBUTE))
}

fn is_option_type(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    let Some(last) = path.path.segments.last() else {
        return false;
    };
    if last.ident != "Option" {
        return false;
    }
    let PathArguments::AngleBracketed(angle) = &last.arguments else {
        return false;
    };
    angle.args.len() == 1 && matches!(angle.args.first(), Some(GenericArgument::Type(_)))
}
