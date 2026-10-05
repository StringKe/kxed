//! `#[resident]` 落在 `impl Resident for Type { .. }` 块上而不是 struct 上：
//! `Resident` 把元数据常量和 `activate`/`handle` 放进同一个 trait，Rust 不
//! 允许拆成两个 `impl` 块，只能补齐业务手写块里缺的常量。

mod args;
mod duration;
mod messages;

use crate::support::postcard::reject_self_describing;
use crate::support::shape::fingerprint;
use crate::support::{resident_path, CratePath};
use args::{default_namespace, parse_arguments};
use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, ImplItem, ItemImpl, LitStr, Type};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let resident = match resident_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let input = parse_macro_input!(item as ItemImpl);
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
        // 省略 `idle` 时写入 `kxed_resident::IDLE_TIMEOUT_UNSET` 的值，运行期改用进程级
        // `residents.idle_timeout`；直接写 `Duration::MAX`，宏产物不依赖 facade 再导出哨兵。
        None => quote!(::std::time::Duration::MAX),
    };
    let tick = match arguments
        .tick
        .as_ref()
        .map(|literal| duration::parse("tick", literal))
    {
        Some(Ok(tokens)) => tokens,
        Some(Err(error)) => return error.to_compile_error().into(),
        // 省略 `tick` 就是不需要周期回调，与 trait 上的默认值一致。
        None => quote!(::std::time::Duration::ZERO),
    };
    let (arms, error_ty) = match (&arguments.messages, &arguments.error) {
        (Some(arms), Some(error)) => (arms, error),
        _ => {
            return missing(
                "messages and error",
                "messages = [MyMessage => MyReply], error = MyError",
            )
        }
    };
    let variants = match messages::variants(arms) {
        Ok(variants) => variants,
        Err(error) => return error.to_compile_error().into(),
    };
    let wire_types = arms
        .iter()
        .flat_map(|arm| [&arm.message, &arm.reply])
        .chain([error_ty]);
    for ty in wire_types {
        if let Err(error) = reject_self_describing(ty, "#[resident] message, reply and error types")
        {
            return error.to_compile_error().into();
        }
    }
    let (max_call, max_reply) = match (arguments.max_call, arguments.max_reply) {
        (Some(call), Some(reply)) => (call, reply),
        _ => {
            return missing(
                "max_call and max_reply",
                "max_call = 16384, max_reply = 16384",
            )
        }
    };
    let namespace = match arguments.namespace.clone() {
        Some(literal) => literal,
        None => match default_namespace(&self_ty) {
            Ok(literal) => literal,
            Err(error) => return error.to_compile_error().into(),
        },
    };
    let shape = fingerprint("resident", &messages::shape_text(arms, error_ty));
    let generated = messages::render(&resident, &self_ty, error_ty, arms, &variants);
    render(
        input,
        &resident,
        RenderArgs {
            self_ty: &self_ty,
            generated,
            error: error_ty,
            max_call,
            max_reply,
            idle,
            tick,
            version: arguments.version.unwrap_or(1),
            namespace,
            kind: arguments.kind,
            shape,
        },
    )
    .into()
}

struct RenderArgs<'a> {
    self_ty: &'a Type,
    generated: messages::Generated,
    error: &'a Type,
    max_call: usize,
    max_reply: usize,
    idle: proc_macro2::TokenStream,
    tick: proc_macro2::TokenStream,
    version: u32,
    namespace: LitStr,
    kind: Option<u16>,
    shape: u64,
}

fn validate_impl(input: &ItemImpl) -> syn::Result<()> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[resident] requires a non-generic impl block; implement Resident for a concrete type",
        ));
    }
    let Some((_, path, _)) = &input.trait_ else {
        return Err(syn::Error::new_spanned(
            input,
            "#[resident] must be applied to `impl Resident for Type { .. }`",
        ));
    };
    match path.segments.last() {
        Some(segment) if segment.ident == "Resident" => {}
        _ => {
            return Err(syn::Error::new_spanned(
                path,
                "#[resident] must be applied to an `impl Resident for Type` block",
            ))
        }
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
                "#[resident] generates Call, Reply and handle from messages; implement Handles<Message> for each message instead",
            ));
        }
    }
    Ok(())
}

fn missing(names: &str, example: &str) -> TokenStream {
    syn::Error::new(
        proc_macro2::Span::call_site(),
        format!("#[resident] requires {names}; add {example}"),
    )
    .to_compile_error()
    .into()
}

fn render(
    mut input: ItemImpl,
    crate_path: &CratePath,
    args: RenderArgs<'_>,
) -> proc_macro2::TokenStream {
    let resident = &crate_path.tokens;
    let RenderArgs {
        self_ty,
        generated: messages::Generated { items, dispatch },
        error,
        max_call,
        max_reply,
        idle,
        tick,
        version,
        namespace,
        kind,
        shape,
    } = args;
    // KIND 只从 NAMESPACE 派生：namespace 才是实体类别的身份，把类型移到别的
    // module 不能悄悄改变 wire kind，否则滚动升级期间新旧进程互相 NotRegistered。
    let kind_expr = kind
        .map(|kind| quote!(#kind))
        .unwrap_or_else(|| quote!(#resident::__resident_kind_of(#namespace)));
    let generated: ItemImpl = syn::parse_quote! {
        impl #resident::Resident for #self_ty {
            #dispatch
            type Error = #error;
            const NAMESPACE: &'static str = #namespace;
            const KIND: u16 = #kind_expr;
            const VERSION: u32 = #version;
            const MAX_ENCODED_CALL_BYTES: usize = #max_call;
            const MAX_ENCODED_REPLY_BYTES: usize = #max_reply;
            const IDLE_TIMEOUT: ::std::time::Duration = #idle;
            const TICK_INTERVAL: ::std::time::Duration = #tick;
        }
    };
    let mut generated_items: Vec<ImplItem> = generated.items;
    generated_items.append(&mut input.items);
    input.items = generated_items;
    // 生成的枚举放在匿名 const 块里，同一 module 的多个 Resident 不会撞名。
    quote! {
        const _: () = {
            #items

            #input
        };

        impl #self_ty {
            #[doc(hidden)]
            pub const __KXED_RESIDENT_SHAPE: u64 = #shape;
        }

        #resident::__inventory::submit! {
            #resident::ResidentDecl {
                kind: <#self_ty as #resident::Resident>::KIND,
                namespace: <#self_ty as #resident::Resident>::NAMESPACE,
                // 重复 kind / namespace 的启动期错误只有类型路径能定位到具体
                // 声明：省略 namespace 的同名类型两条记录其余字段完全相同。
                type_path: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#self_ty)),
                version: <#self_ty as #resident::Resident>::VERSION,
                max_call_bytes: <#self_ty as #resident::Resident>::MAX_ENCODED_CALL_BYTES,
                max_reply_bytes: <#self_ty as #resident::Resident>::MAX_ENCODED_REPLY_BYTES,
                idle_timeout: <#self_ty as #resident::Resident>::IDLE_TIMEOUT,
                erased: #resident::erased_resident::<#self_ty>,
            }
        }

        #resident::__inventory::submit! {
            #resident::__WireShape {
                surface: #resident::__WireSurface::Resident,
                identity: <#self_ty as #resident::Resident>::NAMESPACE,
                version: <#self_ty as #resident::Resident>::VERSION,
                shape: <#self_ty>::__KXED_RESIDENT_SHAPE,
            }
        }
    }
}
