//! `#[kxed::handles]` 落在 `impl Handles<Message> for Type { .. }` 上：消息键取消息类型名的最后一段，
//! 同一 Resident 内唯一即可；改消息类型名等于换一种消息，滚动升级期旧进程按 NotRegistered 拒绝。

use crate::support::postcard::reject_self_describing;
use crate::support::shape::{fingerprint, type_text};
use crate::support::wire::validate_wire_name;
use crate::support::{resident_path, set_once};
use proc_macro::TokenStream;
use quote::quote;
use syn::spanned::Spanned;
use syn::{parse_macro_input, GenericArgument, ImplItem, ItemImpl, LitStr, PathArguments, Type};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let resident = match resident_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let mut name = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("message") {
            let value: LitStr = meta.value()?.parse()?;
            validate_wire_name("handles", "message", &value)?;
            set_once("handles", &mut name, value, &meta)
        } else {
            Err(meta.error("unsupported #[handles] argument; expected message = \"Name\""))
        }
    });
    if let Err(error) = syn::parse::Parser::parse(parser, attr) {
        return error.to_compile_error().into();
    }
    let input = parse_macro_input!(item as ItemImpl);
    let parts = match inspect(&input) {
        Ok(parts) => parts,
        Err(error) => return error.to_compile_error().into(),
    };
    let Parts {
        message,
        reply,
        default_name,
    } = parts;
    let name = name.unwrap_or(default_name);
    for ty in [&message, &reply] {
        if let Err(error) = reject_self_describing(ty, "#[handles] message and reply types") {
            return error.to_compile_error().into();
        }
    }
    let shape = fingerprint(
        "resident-message",
        &format!(
            "message={};reply={};",
            type_text(Some(&message)),
            type_text(Some(&reply))
        ),
    );
    let path = &resident.tokens;
    let private = &resident.private;
    let self_ty = (*input.self_ty).clone();
    quote! {
        #input

        impl #private::HandlesRegistered<#message> for #self_ty {}

        impl #path::ResidentMessage<#self_ty> for #message {
            type Reply = #reply;

            fn into_call(self) -> ::core::option::Option<<#self_ty as #path::Resident>::Call> {
                #private::encode_message(#private::key_of(#name), &self)
            }

            fn from_reply(
                reply: <#self_ty as #path::Resident>::Reply,
            ) -> ::core::option::Option<#reply> {
                #private::decode_reply(reply)
            }
        }

        #private::__inventory::submit! {
            #private::MessageHandlerReg {
                resident: ::core::any::TypeId::of::<#self_ty>,
                namespace: <#self_ty as #path::Resident>::NAMESPACE,
                key: #private::key_of(#name),
                message: #name,
                shape: #shape,
                decodes: #private::decodes::<#message>,
                handle: #private::erased_handle::<#self_ty, #message>,
            }
        }
    }
    .into()
}

struct Parts {
    message: Type,
    reply: Type,
    default_name: LitStr,
}

fn inspect(input: &ItemImpl) -> syn::Result<Parts> {
    let usage = "#[handles] must be applied to `impl Handles<Message> for Type { .. }`";
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[handles] requires a non-generic impl block",
        ));
    }
    let Some((path, _)) = &input.trait_ else {
        return Err(syn::Error::new_spanned(input, usage));
    };
    let segment = path
        .segments
        .last()
        .filter(|segment| segment.ident == "Handles")
        .ok_or_else(|| syn::Error::new_spanned(path, usage))?;
    let message = match &segment.arguments {
        PathArguments::AngleBracketed(arguments) if arguments.args.len() == 1 => {
            match arguments.args.first() {
                Some(GenericArgument::Type(message)) => message.clone(),
                _ => return Err(syn::Error::new_spanned(segment, usage)),
            }
        }
        _ => return Err(syn::Error::new_spanned(segment, usage)),
    };
    let reply = input
        .items
        .iter()
        .find_map(|item| match item {
            ImplItem::Type(alias) if alias.ident == "Reply" => Some(alias.ty.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            syn::Error::new_spanned(
                input,
                "#[handles] requires `type Reply = ..;` in the impl block",
            )
        })?;
    let default_name = match &message {
        Type::Path(path) if path.qself.is_none() => path
            .path
            .segments
            .last()
            .filter(|segment| segment.arguments.is_none())
            .map(|segment| LitStr::new(&segment.ident.to_string(), segment.ident.span())),
        _ => None,
    }
    .ok_or_else(|| {
        syn::Error::new(
            message.span(),
            "#[handles] needs a plain message type name to derive the message key; write #[handles(message = \"Name\")]",
        )
    })?;
    Ok(Parts {
        message,
        reply,
        default_name,
    })
}
