//! `messages = [Message => Reply, ..]` 生成的 wire 枚举、分派入口与每种消息的 `ResidentMessage` 实现。
//! 枚举按声明顺序编码，postcard 写变体序号加 payload，与同序手写枚举字节一致。

use super::args::MessageArm;
use crate::support::shape::type_text;
use crate::support::CratePath;
use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Ident, Type};

/// 变体名取消息类型路径末段，末段重复或带泛型实参时无法得到稳定的变体名，只能改名。
pub(super) fn variants(arms: &[MessageArm]) -> syn::Result<Vec<Ident>> {
    if arms.is_empty() {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "#[resident] messages must list at least one message; write messages = [Message => Reply]",
        ));
    }
    let mut seen: Vec<Ident> = Vec::with_capacity(arms.len());
    for arm in arms {
        let segment = match &arm.message {
            Type::Path(path) if path.qself.is_none() => path.path.segments.last(),
            _ => None,
        };
        let Some(segment) = segment.filter(|segment| segment.arguments.is_none()) else {
            return Err(syn::Error::new_spanned(
                &arm.message,
                "#[resident] message types must be plain type paths without generic arguments",
            ));
        };
        if seen.iter().any(|variant| *variant == segment.ident) {
            return Err(syn::Error::new_spanned(
                &arm.message,
                "#[resident] message types must have distinct last path segments; rename one of them",
            ));
        }
        seen.push(segment.ident.clone());
    }
    Ok(seen)
}

/// 指纹覆盖消息顺序、每种消息与它的 reply：调整顺序、增删消息或改 reply 都改变 wire 形状。
pub(super) fn shape_text(arms: &[MessageArm], error: &Type) -> String {
    let arms = arms
        .iter()
        .map(|arm| {
            format!(
                "{}=>{}",
                type_text(Some(&arm.message)),
                type_text(Some(&arm.reply))
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("messages=[{arms}];error={};", type_text(Some(error)))
}

pub(super) struct Generated {
    pub(super) items: TokenStream,
    pub(super) dispatch: TokenStream,
}

pub(super) fn render(
    resident: &CratePath,
    self_ty: &Type,
    error: &Type,
    arms: &[MessageArm],
    variants: &[Ident],
) -> Generated {
    let path = &resident.tokens;
    let serde = resident.serde();
    let messages: Vec<&Type> = arms.iter().map(|arm| &arm.message).collect();
    let replies: Vec<&Type> = arms.iter().map(|arm| &arm.reply).collect();
    let items = quote! {
        #[doc(hidden)]
        #[allow(private_interfaces, non_camel_case_types)]
        #[derive(#path::__serde::Serialize, #path::__serde::Deserialize)]
        #[serde(crate = #serde)]
        pub enum __KxedCall {
            #(#variants(#messages)),*
        }

        #[doc(hidden)]
        #[allow(private_interfaces, non_camel_case_types)]
        #[derive(#path::__serde::Serialize, #path::__serde::Deserialize)]
        #[serde(crate = #serde)]
        pub enum __KxedReply {
            #(#variants(#replies)),*
        }

        #(
            impl #path::ResidentMessage<#self_ty> for #messages {
                type Reply = #replies;

                fn into_call(self) -> __KxedCall {
                    __KxedCall::#variants(self)
                }

                fn from_reply(reply: __KxedReply) -> ::core::option::Option<#replies> {
                    #[allow(unreachable_patterns)]
                    match reply {
                        __KxedReply::#variants(value) => ::core::option::Option::Some(value),
                        _ => ::core::option::Option::None,
                    }
                }
            }
        )*
    };
    // reply 与 `Handles<M>::Reply` 不一致、消息缺少 `Handles` 实现时，错误落在该消息的声明上。
    let arms_tokens = arms.iter().zip(variants).map(|(arm, variant)| {
        let (message, reply) = (&arm.message, &arm.reply);
        // 只借位置不借卫生性：声明来自 macro_rules 时，生成的 self、message、ctx 仍按调用处解析。
        let at = |ty: &Type| Span::call_site().located_at(ty.span());
        let handled = quote_spanned! {at(message)=>
            <#self_ty as #path::Handles<#message>>::handle(self, message, ctx).await
        };
        quote_spanned! {at(reply)=>
            __KxedCall::#variant(message) => {
                let reply: #reply = #handled?;
                ::core::result::Result::Ok(__KxedReply::#variant(reply))
            }
        }
    });
    let dispatch = quote! {
        type Call = __KxedCall;
        type Reply = __KxedReply;

        async fn handle(
            &mut self,
            call: __KxedCall,
            ctx: &#path::ResidentCtx,
        ) -> ::core::result::Result<__KxedReply, #error> {
            match call {
                #(#arms_tokens)*
            }
        }
    };
    Generated { items, dispatch }
}
