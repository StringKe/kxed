use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use syn::meta::ParseNestedMeta;
use syn::{LitInt, LitStr};

/// 镜像 `kxed_fabric::KIND_RESERVED`：proc-macro crate 不能依赖 Fabric，
/// 只能在这里保留同一个上限，facade 的 macro_contract 测试锁住两者一致。
pub(crate) const KIND_RESERVED_MAX: u16 = 31;

/// 与 Task 注册期的 identity 校验同一条规则，宏在编译期先拦下。
pub(crate) const MAX_WIRE_NAME_BYTES: usize = 256;

pub(crate) fn parse_kind(attribute: &str, meta: &ParseNestedMeta<'_>) -> syn::Result<u16> {
    let literal: LitInt = meta.value()?.parse()?;
    let kind = literal.base10_parse::<u16>().map_err(|_| {
        syn::Error::new_spanned(
            &literal,
            format!("invalid #[{attribute}] kind; use an integer in 32..=65535 or omit kind to derive it"),
        )
    })?;
    if kind <= KIND_RESERVED_MAX {
        return Err(syn::Error::new_spanned(
            &literal,
            format!("#[{attribute}] kind 0..=31 is reserved by the framework; use a value above 31 or omit kind to derive it"),
        ));
    }
    Ok(kind)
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
    Err(syn::Error::new_spanned(
        literal,
        format!("#[{attribute}] {field} must be 1..={MAX_WIRE_NAME_BYTES} visible ASCII characters without spaces, for example {field} = \"orders.created\""),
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
