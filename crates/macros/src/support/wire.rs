use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::meta::ParseNestedMeta;
use syn::{Expr, ExprArray, Lit, LitStr};

/// 与 Task 注册期的名字校验同一条规则，宏在编译期先拦下。
pub(crate) const MAX_WIRE_NAME_BYTES: usize = 256;

/// 已停用的属性参数统一返回带写法指引的编译错误。
pub(crate) fn removed_argument(attribute: &str, meta: &ParseNestedMeta<'_>) -> syn::Error {
    let argument = meta
        .path
        .get_ident()
        .map(ToString::to_string)
        .unwrap_or_default();
    let fix = match argument.as_str() {
        "identity" | "namespace" | "message" => {
            format!("`{argument}` is renamed to `name`; write name = \"..\"")
        }
        "version" => "payloads are self-describing and `version` is removed; give a new field #[serde(default)] so old and new processes interoperate".to_owned(),
        "kind" => "the 64-bit key is derived from `name`; keep the old name with name = \"OldName\" when renaming the type or function".to_owned(),
        _ => format!("remove `{argument}`"),
    };
    meta.error(format!(
        "#[{attribute}] no longer accepts {argument}; {fix}"
    ))
}

pub(crate) fn is_removed_argument(meta: &ParseNestedMeta<'_>) -> bool {
    ["identity", "namespace", "message", "version", "kind"]
        .iter()
        .any(|name| meta.path.is_ident(name))
}

/// `aliases = ["OldName", ..]`：每个别名按 `name` 的同一规则校验。
pub(crate) fn parse_aliases(
    attribute: &str,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<Vec<LitStr>> {
    let array: ExprArray = meta.value()?.parse()?;
    aliases_of(attribute, &array)
}

pub(crate) fn aliases_of(attribute: &str, array: &ExprArray) -> syn::Result<Vec<LitStr>> {
    let hint =
        format!("#[{attribute}] aliases must be string literals; write aliases = [\"OldName\"]");
    array
        .elems
        .iter()
        .map(|element| match element {
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(alias) => {
                    validate_wire_name(attribute, "aliases", alias)?;
                    Ok(alias.clone())
                }
                other => Err(syn::Error::new_spanned(other, &hint)),
            },
            other => Err(syn::Error::new_spanned(other, &hint)),
        })
        .collect()
}

pub(crate) fn parse_name(attribute: &str, meta: &ParseNestedMeta<'_>) -> syn::Result<LitStr> {
    let literal: LitStr = meta.value()?.parse()?;
    validate_wire_name(attribute, "name", &literal)?;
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
        "resident" => "chat.room",
        "on" => "billing.on_paid",
        _ => "orders.created",
    };
    let example = match field {
        "aliases" => format!("aliases = [\"{example}\"]"),
        _ => format!("{field} = \"{example}\""),
    };
    Err(syn::Error::new_spanned(
        literal,
        format!(
            "#[{attribute}] {field} must be 1..={MAX_WIRE_NAME_BYTES} visible ASCII characters without spaces, for example {example}"
        ),
    ))
}

/// 缺省名字是类型名或函数名，不带 crate 与 module 前缀：拆分 crate、移动 module 都不改变它。
pub(crate) fn default_name(explicit: Option<&LitStr>, name: &impl ToTokens) -> TokenStream {
    match explicit {
        Some(name) => quote!(#name),
        None => quote!(::core::stringify!(#name)),
    }
}

/// 声明所在的完整路径，只用于冲突诊断，指出两条同名声明各在哪里。
pub(crate) fn declaration_source(name: &impl ToTokens) -> TokenStream {
    quote!(::core::concat!(
        ::core::module_path!(),
        "::",
        ::core::stringify!(#name)
    ))
}
