use crate::support::wire::{is_removed_argument, parse_name, removed_argument};
use crate::support::{parse_integer, set_once};
use proc_macro::TokenStream;
use syn::ext::IdentExt;
use syn::{LitStr, Type};

#[derive(Default)]
pub(super) struct Arguments {
    pub(super) name: Option<LitStr>,
    pub(super) error: Option<Type>,
    pub(super) max_call: Option<usize>,
    pub(super) max_reply: Option<usize>,
    pub(super) idle: Option<LitStr>,
    pub(super) tick: Option<LitStr>,
}

const MESSAGES_REMOVED: &str = "#[resident] no longer lists messages; annotate each `impl Handles<Message> for Type` with #[kxed::handles]";

pub(super) fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let value = parse_name("resident", &meta)?;
            set_once("resident", &mut arguments.name, value, &meta)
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
        } else if meta.path.is_ident("idle_timeout") {
            Err(meta.error("#[resident] uses `idle = \"5m\"` instead of `idle_timeout`"))
        } else if meta.path.is_ident("tick_interval") {
            Err(meta.error("#[resident] uses `tick = \"1s\"` instead of `tick_interval`"))
        } else if is_removed_argument(&meta) {
            Err(removed_argument("resident", &meta))
        } else {
            Err(meta.error("unsupported #[resident] argument; expected name, error, max_call, max_reply, idle or tick"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(arguments)
}

/// 缺省名字只取类型名最后一段以解耦模块路径变化；含泛型实参或非 ASCII 字符的类型名必须显式声明 `name`。
pub(super) fn default_name(self_ty: &Type) -> syn::Result<LitStr> {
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
                "#[resident] default name requires an ASCII type name; write `name = \"...\"`",
            ))
        }
        _ => Err(syn::Error::new_spanned(
            self_ty,
            "#[resident] default name requires a plain type name without generic arguments; write `name = \"...\"`",
        )),
    }
}
