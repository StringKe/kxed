//! `#[resident]` 作用于 `impl Resident for Type { .. }` 块：`Resident` 将元数据常量与 `activate` 定义在同一 trait 内，宏原地补齐关联常量与消息分派方法。

mod args;
mod duration;
mod error;

use crate::support::shape::{fingerprint, type_text};
use crate::support::{CratePath, resident_path};
use args::{default_name, parse_arguments};
use error::{ActivateError, activate_error, is_app_err, replace_self, serializable_error};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{ImplItem, Item, ItemImpl, LitStr, Type, parse_macro_input};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let resident = match resident_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input =
        match parse_macro_input!(item as Item) {
            Item::Impl(input) => input,
            Item::Struct(item_struct) => return syn::Error::new_spanned(
                &item_struct.ident,
                "#[resident] goes on `impl Resident for Type { .. }`, not on the struct definition",
            )
            .to_compile_error()
            .into(),
            other => {
                return syn::Error::new_spanned(other, IMPL_USAGE)
                    .to_compile_error()
                    .into();
            }
        };
    let self_ty: Type = (*input.self_ty).clone();
    if let Err(error) = validate_impl(&input) {
        return error.to_compile_error().into();
    }
    let arguments = match parse_arguments(attr) {
        Ok(arguments) => arguments,
        Err(error) => return error.to_compile_error().into(),
    };
    let idle = match arguments
        .idle
        .as_ref()
        .map(|literal| duration::parse("idle", literal))
    {
        Some(Ok(tokens)) => tokens,
        Some(Err(error)) => return error.to_compile_error().into(),
        // 省略 `idle` 时写入 `Duration::MAX`（即 `kxed_runtime::resident::IDLE_TIMEOUT_UNSET`），运行期落回进程级 `residents.idle_timeout`。
        None => quote!(::std::time::Duration::MAX),
    };
    let tick = match arguments
        .tick
        .as_ref()
        .map(|literal| duration::parse("tick", literal))
    {
        Some(Ok(tokens)) => tokens,
        Some(Err(error)) => return error.to_compile_error().into(),
        // 省略 `tick` 表示无需周期回调，与 trait 默认值一致。
        None => quote!(::std::time::Duration::ZERO),
    };
    let private = &resident.private;
    let limit = |bytes: Option<usize>| {
        bytes.map_or_else(
            || quote!(#private::MAX_RESIDENT_MESSAGE_BYTES),
            |bytes| quote!(#bytes),
        )
    };
    let max_call = limit(arguments.max_call);
    let max_reply = limit(arguments.max_reply);
    let name = match arguments.name.clone() {
        Some(literal) => literal,
        None => match default_name(&self_ty) {
            Ok(literal) => literal,
            Err(error) => return error.to_compile_error().into(),
        },
    };
    let inferred = match &arguments.error {
        Some(error) => ActivateError::Concrete(error.clone()),
        None => activate_error(&input),
    };
    // 推断出的 `kxed::AppErr` 归并为缺省指纹，使省略与显式写出 `AppErr` 的节点共享同一形状。
    let (error_text, error) = match inferred {
        ActivateError::Concrete(error) if arguments.error.is_some() || !is_app_err(&error) => {
            (type_text(Some(&error)), quote!(#error))
        }
        ActivateError::Alias(result) => (
            format!("<{}>::Error", type_text(Some(&result))),
            quote_spanned!(result.span()=> <#result as #private::__ResidentResult>::Error),
        ),
        _ => ("AppErr".to_owned(), quote!(#private::__AppErr)),
    };
    let shape = fingerprint("resident", &format!("error={error_text};"));
    let mut expanded = serializable_error(private, &replace_self(error.clone(), &self_ty));
    expanded.extend(render(
        input,
        &resident,
        RenderArgs {
            self_ty: &self_ty,
            error,
            max_call,
            max_reply,
            idle,
            tick,
            name,
            shape,
        },
    ));
    expanded.into()
}

/// 省略 `max_call`、`max_reply` 时取协议上限 `MAX_RESIDENT_MESSAGE_BYTES`，声明只用来收紧。
struct RenderArgs<'a> {
    self_ty: &'a Type,
    error: proc_macro2::TokenStream,
    max_call: proc_macro2::TokenStream,
    max_reply: proc_macro2::TokenStream,
    idle: proc_macro2::TokenStream,
    tick: proc_macro2::TokenStream,
    name: LitStr,
    shape: u64,
}

const IMPL_USAGE: &str = "#[resident] must be applied to `impl Resident for Type { .. }`";

fn validate_impl(input: &ItemImpl) -> syn::Result<()> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[resident] requires a non-generic impl block; implement Resident for a concrete type",
        ));
    }
    let Some((path, _)) = &input.trait_ else {
        return Err(syn::Error::new_spanned(input, IMPL_USAGE));
    };
    match path.segments.last() {
        Some(segment) if segment.ident == "Resident" => {}
        _ => return Err(syn::Error::new_spanned(path, IMPL_USAGE)),
    }
    for item in &input.items {
        let generated = match item {
            ImplItem::Fn(function) if function.sig.ident == "handle" => Some(&function.sig.ident),
            ImplItem::Type(alias) if alias.ident == "Call" || alias.ident == "Reply" => {
                Some(&alias.ident)
            }
            _ => None,
        };
        if let Some(ident) = generated {
            return Err(syn::Error::new_spanned(
                ident,
                "#[resident] generates Call, Reply and handle; annotate each `impl Handles<Message> for Type` with #[kxed::handles] instead",
            ));
        }
    }
    Ok(())
}

fn render(
    mut input: ItemImpl,
    crate_path: &CratePath,
    args: RenderArgs<'_>,
) -> proc_macro2::TokenStream {
    let private = &crate_path.private;
    let RenderArgs {
        self_ty,
        error,
        max_call,
        max_reply,
        idle,
        tick,
        name,
        shape,
    } = args;
    // KEY 仅从名字派生：名字即实体类别身份，移动模块路径不会改变键。
    let generated: ItemImpl = syn::parse_quote! {
        impl #private::Resident for #self_ty {
            type Call = #private::ResidentCall;
            type Reply = #private::ResidentReply;
            type Error = #error;
            const NAME: &'static str = #name;
            const KEY: u64 = #private::key_of(#name);
            const MAX_ENCODED_CALL_BYTES: usize = #max_call;
            const MAX_ENCODED_REPLY_BYTES: usize = #max_reply;
            const IDLE_TIMEOUT: ::std::time::Duration = #idle;
            const TICK_INTERVAL: ::std::time::Duration = #tick;

            async fn handle(
                &mut self,
                call: #private::ResidentCall,
                ctx: &#private::ResidentCtx,
            ) -> ::core::result::Result<#private::ResidentReply, #error> {
                #private::dispatch_message::<Self>(self, call, ctx).await
            }

            fn accepts(call: &#private::ResidentCall) -> bool {
                #private::accepts_message::<Self>(call)
            }
        }
    };
    let mut generated_items: Vec<ImplItem> = generated.items;
    generated_items.append(&mut input.items);
    input.items = generated_items;
    quote! {
        #input

        impl #self_ty {
            #[doc(hidden)]
            pub const __KXED_RESIDENT_SHAPE: u64 = #shape;
        }

        #private::__inventory::submit! {
            #private::ResidentRegistration {
                key: <#self_ty as #private::Resident>::KEY,
                name: <#self_ty as #private::Resident>::NAME,
                // 省略 `name` 的同名类型其余注册字段完全一致，启动期重复键/名字诊断靠 `type_path` 定位具体声明。
                type_path: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#self_ty)),
                max_call_bytes: <#self_ty as #private::Resident>::MAX_ENCODED_CALL_BYTES,
                max_reply_bytes: <#self_ty as #private::Resident>::MAX_ENCODED_REPLY_BYTES,
                idle_timeout: <#self_ty as #private::Resident>::IDLE_TIMEOUT,
                erased: #private::erased_resident::<#self_ty>,
            }
        }

        #private::__inventory::submit! {
            #private::__WireShape {
                surface: #private::__WireSurface::Resident,
                identity: <#self_ty as #private::Resident>::NAME,
                version: 1,
                shape: <#self_ty>::__KXED_RESIDENT_SHAPE,
            }
        }
    }
}
