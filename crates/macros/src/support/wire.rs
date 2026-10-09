use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use syn::meta::ParseNestedMeta;
use syn::{Expr, ExprArray, Lit, LitStr};

/// 与 Task 注册期的 identity 校验同一条规则，宏在编译期先拦下。
pub(crate) const MAX_WIRE_NAME_BYTES: usize = 256;

/// 键由 identity 或 namespace 派生为 64 位，不再手工指定；旧写法给出该宏实际接受的迁移写法。
pub(crate) fn removed_kind(attribute: &str, meta: &ParseNestedMeta<'_>) -> syn::Error {
    let migration = match attribute {
        "resident" => "the 64-bit key is derived from the namespace; keep the old namespace with namespace = \"OldName\" when renaming the type, a different namespace is a different kind of entity",
        "dispatch" => "the 64-bit key is derived from the identity; keep the old identity with identity = \"old::name\" when renaming the function",
        _ => "the 64-bit key is derived from the identity; keep a renamed identity with aliases = [\"old::Name\"]",
    };
    meta.error(format!(
        "#[{attribute}] no longer accepts kind; {migration}"
    ))
}

/// `aliases = ["old::Name", ..]`：每个别名按 identity 的同一规则校验。
pub(crate) fn parse_aliases(
    attribute: &str,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<Vec<LitStr>> {
    let array: ExprArray = meta.value()?.parse()?;
    array
        .elems
        .iter()
        .map(|element| match element {
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(alias) => {
                    validate_wire_name(attribute, "aliases", alias)?;
                    Ok(alias.clone())
                }
                other => Err(syn::Error::new_spanned(other, alias_hint(attribute))),
            },
            other => Err(syn::Error::new_spanned(other, alias_hint(attribute))),
        })
        .collect()
}

fn alias_hint(attribute: &str) -> String {
    format!("#[{attribute}] aliases must be string literals; write aliases = [\"old::Name\"]")
}

pub(crate) fn parse_identity(attribute: &str, meta: &ParseNestedMeta<'_>) -> syn::Result<LitStr> {
    parse_wire_name(attribute, "identity", meta)
}

pub(crate) fn parse_wire_name(
    attribute: &str,
    field: &str,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<LitStr> {
    let literal: LitStr = meta.value()?.parse()?;
    validate_wire_name(attribute, field, &literal)?;
    Ok(literal)
}

pub(crate) fn validate_wire_name(
    attribute: &str,
    field: &str,
    literal: &LitStr,
) -> syn::Result<()> {
    let value = literal.value();
    let valid = !value.is_empty()
        && value.len() <= MAX_WIRE_NAME_BYTES
        && value.bytes().all(|byte| byte.is_ascii_graphic());
    if valid {
        return Ok(());
    }
    let example = match attribute {
        "task" => "reports.generate",
        "dispatch" => "pricing.quote",
        "handles" => "room.score",
        "on" => "billing.on_paid",
        _ => "orders.created",
    };
    let example = match field {
        "aliases" => format!("aliases = [\"{example}\"]"),
        _ => format!("{field} = \"{example}\""),
    };
    Err(syn::Error::new_spanned(
        literal,
        format!("#[{attribute}] {field} must be 1..={MAX_WIRE_NAME_BYTES} visible ASCII characters without spaces, for example {example}"),
    ))
}

/// 缺省 identity 是 crate 名加类型名或函数名：移动 module 不改变它，持久记录与派生 kind 随之稳定。
pub(crate) fn default_identity(explicit: Option<&LitStr>, name: &impl ToTokens) -> TokenStream {
    match explicit {
        Some(identity) => quote!(#identity),
        None => quote!(concat!(env!("CARGO_CRATE_NAME"), "::", stringify!(#name))),
    }
}

/// 声明所在的完整路径，只用于冲突诊断，指出两条同 identity 声明各在哪里。
pub(crate) fn declaration_source(name: &impl ToTokens) -> TokenStream {
    quote!(concat!(module_path!(), "::", stringify!(#name)))
}
