use crate::support::wire::{parse_identity, parse_kind};
use crate::support::{parse_version, set_once};
use proc_macro::TokenStream;
use quote::quote;
use syn::LitStr;

/// 版本从 1 起算，与 `#[event]` 同一条规则：改动参数或返回形状的人必须显式写
/// `version = N` 抬升，否则滚动升级期两侧同一个 kind 会互相错解。
const FIRST_VERSION: u32 = 1;

const PUBLIC_ONLY_ATTRS: [&str; 3] = ["doc", "deprecated", "must_use"];
const LINT_ATTRS: [&str; 4] = ["allow", "warn", "deny", "forbid"];

/// `#[dispatch]`、`#[task]` 与 `#[resident]` 共用同一张 u16 kind 表，派生 kind
/// 碰撞时改函数名会连带改掉调用点，所以和 `#[task]` 一样支持显式 kind 与 identity。
pub(super) struct DispatchArgs {
    pub(super) kind: Option<u16>,
    pub(super) version: u32,
    pub(super) identity: Option<LitStr>,
}

pub(super) fn parse_attr(attr: TokenStream) -> syn::Result<DispatchArgs> {
    let mut kind = None;
    let mut version = None;
    let mut identity = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("kind") {
            let value = parse_kind("dispatch", &meta)?;
            set_once("dispatch", &mut kind, value, &meta)
        } else if meta.path.is_ident("version") {
            let value = parse_version("dispatch", &meta)?;
            set_once("dispatch", &mut version, value, &meta)
        } else if meta.path.is_ident("identity") {
            let value = parse_identity("dispatch", &meta)?;
            set_once("dispatch", &mut identity, value, &meta)
        } else {
            Err(meta.error("unsupported #[dispatch] argument; expected kind, version or identity"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(DispatchArgs {
        kind,
        version: version.unwrap_or(FIRST_VERSION),
        identity,
    })
}

/// 公开入口是用户可见的函数，文档、弃用与 lint 属性属于它；函数体移到私有函数后，
/// 作用于函数体的属性（lint、其他属性宏）留在私有函数上。`cfg` 在宏展开之前已由 rustc 求值。
pub(super) fn split_attrs(attrs: &[syn::Attribute]) -> (Vec<syn::Attribute>, Vec<syn::Attribute>) {
    let named =
        |attr: &syn::Attribute, names: &[&str]| names.iter().any(|name| attr.path().is_ident(name));
    let (public_only, local): (Vec<_>, Vec<_>) = attrs
        .iter()
        .cloned()
        .partition(|attr| named(attr, &PUBLIC_ONLY_ATTRS));
    let lints = local
        .iter()
        .filter(|attr| named(attr, &LINT_ATTRS))
        .cloned();
    (public_only.into_iter().chain(lints).collect(), local)
}

/// `#[instrument]` 缺省以函数名作 span 名，函数体移到私有函数后要补回业务函数名；显式 `name` 保持不变。
pub(super) fn name_instrument_span(attr: syn::Attribute, bare: &str) -> syn::Attribute {
    let is_instrument = attr
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "instrument");
    if !is_instrument {
        return attr;
    }
    let path = attr.path().clone();
    let named = match &attr.meta {
        syn::Meta::Path(_) => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if list.tokens.is_empty() => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if !names_span(&list.tokens) => {
            let tokens = &list.tokens;
            Some(quote! { #[#path(name = #bare, #tokens)] })
        }
        _ => None,
    };
    let Some(named) = named else {
        return attr;
    };
    syn::parse::Parser::parse2(syn::Attribute::parse_outer, named)
        .ok()
        .and_then(|mut attrs| attrs.pop())
        .unwrap_or(attr)
}

fn names_span(tokens: &proc_macro2::TokenStream) -> bool {
    let mut previous_is_name = false;
    for token in tokens.clone() {
        match &token {
            proc_macro2::TokenTree::Punct(punct) if previous_is_name && punct.as_char() == '=' => {
                return true
            }
            proc_macro2::TokenTree::Ident(ident) => previous_is_name = ident == "name",
            _ => previous_is_name = false,
        }
    }
    false
}
