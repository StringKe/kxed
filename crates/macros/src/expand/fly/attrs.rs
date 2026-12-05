use syn::{Attribute, Data, DeriveInput, Field, Fields, Ident, LitStr, Type};

pub(crate) struct StructAttrs {
    pub(crate) fields_mod: Option<Ident>,
}

pub(crate) struct RecordField {
    pub(crate) ident: Ident,
    pub(crate) key: String,
    pub(crate) is_id: bool,
    pub(crate) is_skipped: bool,
}

pub(crate) struct FormField {
    pub(crate) ident: Ident,
    pub(crate) ty: Type,
    pub(crate) key: String,
    pub(crate) is_trimmed: bool,
    pub(crate) is_default: bool,
    pub(crate) is_skipped: bool,
}

pub(crate) fn named_fields<'a>(
    input: &'a DeriveInput,
    macro_name: &str,
) -> syn::Result<&'a syn::FieldsNamed> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("#[derive({macro_name})] only supports structs with named fields"),
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("#[derive({macro_name})] requires named fields"),
        ));
    };
    Ok(fields)
}

pub(crate) fn parse_struct_attrs(attrs: &[Attribute]) -> syn::Result<StructAttrs> {
    let mut fields_mod = None;
    for attr in attrs {
        if !attr.path().is_ident("fly") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("fields_mod") {
                let value: LitStr = meta.value()?.parse()?;
                let ident: Ident = value.parse().map_err(|_| {
                    syn::Error::new_spanned(&value, "invalid #[fly(fields_mod = \"...\")] ident")
                })?;
                if fields_mod.replace(ident).is_some() {
                    return Err(meta.error("duplicate #[fly(fields_mod)] argument"));
                }
                Ok(())
            } else {
                Err(meta.error("unsupported struct-level #[fly(...)] argument"))
            }
        })?;
    }
    Ok(StructAttrs { fields_mod })
}

pub(crate) fn parse_record_field(field: &Field) -> syn::Result<RecordField> {
    let ident = field
        .ident
        .clone()
        .ok_or_else(|| syn::Error::new_spanned(field, "expected named field"))?;
    let mut rename = serde_rename(&field.attrs);
    let mut is_id = false;
    let mut is_skipped = false;

    for attr in &field.attrs {
        if !attr.path().is_ident("fly") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("id") {
                if is_id {
                    return Err(meta.error("duplicate #[fly(id)] on the same field"));
                }
                is_id = true;
                Ok(())
            } else if meta.path.is_ident("skip") {
                is_skipped = true;
                Ok(())
            } else if meta.path.is_ident("rename") {
                let value: LitStr = meta.value()?.parse()?;
                let text = value.value();
                if text.trim().is_empty() {
                    return Err(syn::Error::new_spanned(
                        &value,
                        "#[fly(rename = \"...\")] must not be empty",
                    ));
                }
                rename = Some(text);
                Ok(())
            } else {
                Err(meta.error("unsupported #[fly(...)] argument on FlyRecord field"))
            }
        })?;
    }

    if is_id && is_skipped {
        return Err(syn::Error::new_spanned(
            &ident,
            "primary key field cannot be marked both #[fly(id)] and #[fly(skip)]",
        ));
    }

    let key = rename.unwrap_or_else(|| clean_ident(&ident));
    Ok(RecordField {
        ident,
        key,
        is_id,
        is_skipped,
    })
}

pub(crate) fn parse_form_field(field: &Field) -> syn::Result<FormField> {
    let ident = field
        .ident
        .clone()
        .ok_or_else(|| syn::Error::new_spanned(field, "expected named field"))?;
    let mut rename = serde_rename(&field.attrs);
    let mut is_trimmed = false;
    let mut is_default = false;
    let mut is_skipped = false;

    for attr in &field.attrs {
        if !attr.path().is_ident("fly") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("trim") {
                is_trimmed = true;
                Ok(())
            } else if meta.path.is_ident("default") {
                is_default = true;
                Ok(())
            } else if meta.path.is_ident("skip") {
                is_skipped = true;
                Ok(())
            } else if meta.path.is_ident("rename") {
                let value: LitStr = meta.value()?.parse()?;
                let text = value.value();
                if text.trim().is_empty() {
                    return Err(syn::Error::new_spanned(
                        &value,
                        "#[fly(rename = \"...\")] must not be empty",
                    ));
                }
                rename = Some(text);
                Ok(())
            } else {
                Err(meta.error("unsupported #[fly(...)] argument on FlyForm field"))
            }
        })?;
    }

    let key = rename.unwrap_or_else(|| clean_ident(&ident));
    Ok(FormField {
        ident,
        ty: field.ty.clone(),
        key,
        is_trimmed,
        is_default,
        is_skipped,
    })
}

fn serde_rename(attrs: &[Attribute]) -> Option<String> {
    let mut renamed = None;
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                if let Ok(value) = meta.value().and_then(|input| input.parse::<LitStr>()) {
                    renamed = Some(value.value());
                }
            }
            Ok(())
        });
    }
    renamed
}

pub(crate) fn clean_ident(ident: &Ident) -> String {
    let raw = ident.to_string();
    raw.strip_prefix("r#").unwrap_or(&raw).to_owned()
}

pub(crate) fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn to_screaming_snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch);
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out
}
