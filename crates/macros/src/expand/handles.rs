//! `#[kxed::handles]` 标在 `impl Handles<Message> for Type { .. }` 上：消息名缺省取消息类型名的末段，同一 Resident 内唯一即可；滚动升级期未登记该消息的对端按 `NotRegistered` 拒绝。

use crate::support::shape::{fingerprint, type_text};
use crate::support::wire::{is_removed_argument, parse_name, removed_argument};
use crate::support::{resident_path, set_once};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{
    GenericArgument, ImplItem, Item, ItemImpl, LitStr, PathArguments, ReturnType, Type,
    parse_macro_input,
};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let resident = match resident_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let mut name = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let value = parse_name("handles", &meta)?;
            set_once("handles", &mut name, value, &meta)
        } else if is_removed_argument(&meta) {
            Err(removed_argument("handles", &meta))
        } else {
            Err(meta.error("unsupported #[handles] argument; expected name = \"Name\""))
        }
    });
    if let Err(error) = syn::parse::Parser::parse(parser, attr) {
        return error.to_compile_error().into();
    }
    let input = match parse_macro_input!(item as Item) {
        Item::Impl(input) => input,
        other => {
            return syn::Error::new_spanned(
                other,
                "#[handles] must be applied to `impl Handles<Message> for Type { .. }`",
            )
            .to_compile_error()
            .into();
        }
    };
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
    let shape = fingerprint(
        "resident-message",
        &format!(
            "message={};reply={};",
            type_text(Some(&message)),
            type_text(Some(&reply))
        ),
    );
    let private = &resident.private;
    let self_ty = (*input.self_ty).clone();
    let same_return = handle_return(&input)
        .filter(|_| !mentions_self(quote!(#reply)))
        .map(|output| same_return(private, &self_ty, &reply, output));
    quote! {
        #same_return

        #input

        impl #private::HandlesAttribute<#message> for #self_ty {}

        impl #private::ResidentMessage<#self_ty> for #message {
            type Reply = #reply;

            fn into_call(
                self,
            ) -> ::core::result::Result<
                <#self_ty as #private::Resident>::Call,
                #private::ResidentCallError<<#self_ty as #private::Resident>::Error>,
            > {
                #private::encode_message(
                    #private::key_of(#name),
                    &self,
                    <#self_ty as #private::Resident>::MAX_ENCODED_CALL_BYTES,
                )
            }

            fn from_reply(
                reply: <#self_ty as #private::Resident>::Reply,
            ) -> ::core::option::Option<#reply> {
                #private::decode_reply(reply)
            }
        }

        #private::__inventory::submit! {
            #private::MessageHandlerRegistration {
                resident: ::core::any::TypeId::of::<#self_ty>,
                resident_name: <#self_ty as #private::Resident>::NAME,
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

/// 比较 `async fn handle` 的整个返回类型，`kxed::Result<T>` 与应用自己的别名在类型检查时展开，同样被守卫覆盖。
fn handle_return(input: &ItemImpl) -> Option<&Type> {
    let function = input.items.iter().find_map(|item| match item {
        ImplItem::Fn(function)
            if function.sig.ident == "handle" && function.sig.asyncness.is_some() =>
        {
            Some(function)
        }
        _ => None,
    })?;
    let ReturnType::Type(_, output) = &function.sig.output else {
        return None;
    };
    match &**output {
        output @ Type::Path(_) if !mentions_self(quote!(#output)) => Some(output),
        _ => None,
    }
}

/// 含 `Self` 的返回类型在 impl 块外的 `const` 里写不出来，交给 rustc 原生报错。
fn mentions_self(tokens: proc_macro2::TokenStream) -> bool {
    tokens.into_iter().any(|tree| match tree {
        proc_macro2::TokenTree::Ident(ident) => ident == "Self",
        proc_macro2::TokenTree::Group(group) => mentions_self(group.stream()),
        _ => false,
    })
}

/// 结构体字段的泛型约束在 wfcheck 阶段失败，先于 rustc 对 RPITIT 投影给出的 E0271，并带上改法。
fn same_return(
    private: &proc_macro2::TokenStream,
    self_ty: &Type,
    reply: &Type,
    output: &Type,
) -> proc_macro2::TokenStream {
    quote_spanned! {output.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`handle` returns `{Self}`, the Resident requires `{Declared}`",
                label = "change the return type to `{Declared}`",
                note = "every `handle` of a Resident returns `Result<Reply, E>` with the error declared by `#[resident]` (`error = ..`, or the `E` of `activate`'s `Result<Self, E>`); `kxed::Result` is only for `main`; convert other errors with `map_err` or a `From` impl and `?`; the following E0271 has the same cause"
            )]
            trait HandleReturnIs<Declared> {}
            #[diagnostic::do_not_recommend]
            impl<T> HandleReturnIs<T> for T {}
            #[allow(dead_code)]
            struct HandleMustReturnDeclared<T: HandleReturnIs<D>, D>(
                ::core::marker::PhantomData<(T, D)>,
            );
            #[allow(dead_code)]
            struct __KxedHandleReturnGuard(
                HandleMustReturnDeclared<
                    #output,
                    ::core::result::Result<#reply, <#self_ty as #private::Resident>::Error>,
                >,
            );
        };
    }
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
            "#[handles] needs a plain message type name to derive the message key; write #[handles(name = \"Name\")]",
        )
    })?;
    Ok(Parts {
        message,
        reply,
        default_name,
    })
}
