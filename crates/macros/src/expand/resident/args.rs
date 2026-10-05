use crate::support::wire::removed_kind;
use crate::support::{parse_integer, parse_version, set_once};
use proc_macro::TokenStream;
use syn::ext::IdentExt;
use syn::{LitStr, Type};

#[derive(Default)]
pub(super) struct Arguments {
    pub(super) namespace: Option<LitStr>,
    pub(super) error: Option<Type>,
    pub(super) max_call: Option<usize>,
    pub(super) max_reply: Option<usize>,
    pub(super) idle: Option<LitStr>,
    pub(super) tick: Option<LitStr>,
    pub(super) version: Option<u32>,
}

const MESSAGES_REMOVED: &str = "#[resident] no longer lists messages; annotate each `impl Handles<Message> for Type` with #[kxed::handles]";

pub(super) fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("namespace") {
            let value = meta.value()?.parse()?;
            set_once("resident", &mut arguments.namespace, value, &meta)
        } else if meta.path.is_ident("messages")
            || meta.path.is_ident("call")
            || meta.path.is_ident("reply")
        {
            Err(meta.error(MESSAGES_REMOVED))
        } else if meta.path.is_ident("error") {
            let value = meta.value()?.parse()?;
            set_once("resident", &mut arguments.error, value, &meta)
        } else if meta.path.is_ident("max_call") {
            let value = parse_integer("resident", &meta)?;
            set_once("resident", &mut arguments.max_call, value, &meta)
        } else if meta.path.is_ident("max_reply") {
            let value = parse_integer("resident", &meta)?;
            set_once("resident", &mut arguments.max_reply, value, &meta)
        } else if meta.path.is_ident("idle") {
            let value = meta.value()?.parse()?;
            set_once("resident", &mut arguments.idle, value, &meta)
        } else if meta.path.is_ident("tick") {
            let value = meta.value()?.parse()?;
            set_once("resident", &mut arguments.tick, value, &meta)
        } else if meta.path.is_ident("version") {
            let value = parse_version("resident", &meta)?;
            set_once("resident", &mut arguments.version, value, &meta)
        } else if meta.path.is_ident("kind") {
            Err(removed_kind("resident", &meta))
        } else {
            Err(meta.error("unsupported #[resident] argument; expected namespace, error, max_call, max_reply, idle, tick or version"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(arguments)
}

/// 默认 namespace 只取类型名最后一段：module 路径或写法变化不能改变实体身份，
/// 泛型实参、非 ASCII 名称无法得到稳定合法的 namespace，只能显式声明。
pub(super) fn default_namespace(self_ty: &Type) -> syn::Result<LitStr> {
    let segment = match self_ty {
        Type::Path(path) if path.qself.is_none() => path.path.segments.last(),
        _ => None,
    };
    match segment {
        Some(segment) if segment.arguments.is_none() => {
            let name = segment.ident.unraw().to_string();
            if name.is_ascii() {
                return Ok(LitStr::new(&name, segment.ident.span()));
            }
            Err(syn::Error::new_spanned(
                &segment.ident,
                "#[resident] default namespace requires an ASCII type name; write `namespace = \"...\"`",
            ))
        }
        _ => Err(syn::Error::new_spanned(
            self_ty,
            "#[resident] default namespace requires a plain type name without generic arguments; write `namespace = \"...\"`",
        )),
    }
}
