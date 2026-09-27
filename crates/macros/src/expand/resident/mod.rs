//! `#[resident]` 落在 `impl Resident for Type { .. }` 块上而不是 struct 上：
//! `Resident` 把元数据常量和 `activate`/`handle` 放进同一个 trait，Rust 不
//! 允许拆成两个 `impl` 块，只能补齐业务手写块里缺的常量。

mod duration;

use crate::support::{parse_integer, parse_version, resident_path, set_once};
use proc_macro::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{parse_macro_input, ImplItem, ItemImpl, LitStr, Type};

#[derive(Default)]
struct Arguments {
    namespace: Option<LitStr>,
    call: Option<Type>,
    reply: Option<Type>,
    error: Option<Type>,
    max_call: Option<usize>,
    max_reply: Option<usize>,
    idle: Option<LitStr>,
    tick: Option<LitStr>,
    version: Option<u32>,
    kind: Option<u16>,
}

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
        // 省略 `idle` 时写入 `kxed_resident::IDLE_TIMEOUT_UNSET` 的值，运行期
        // 改用进程级 `residents.idle_timeout`。这里直接写 `Duration::MAX` 而
        // 不是引用那个常量，避免宏产物依赖 facade 再导出一次哨兵。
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
    let (call, reply, error_ty) = match (&arguments.call, &arguments.reply, &arguments.error) {
        (Some(call), Some(reply), Some(error)) => (call, reply, error),
        _ => return missing("call, reply and error"),
    };
    let (max_call, max_reply) = match (arguments.max_call, arguments.max_reply) {
        (Some(call), Some(reply)) => (call, reply),
        _ => return missing("max_call and max_reply"),
    };
    let namespace = match arguments.namespace.clone() {
        Some(literal) => literal,
        None => match default_namespace(&self_ty) {
            Ok(literal) => literal,
            Err(error) => return error.to_compile_error().into(),
        },
    };
    render(
        input,
        &resident.tokens,
        RenderArgs {
            self_ty: &self_ty,
            call,
            reply,
            error: error_ty,
            max_call,
            max_reply,
            idle,
            tick,
            version: arguments.version.unwrap_or(1),
            namespace,
            kind: arguments.kind,
        },
    )
    .into()
}

struct RenderArgs<'a> {
    self_ty: &'a Type,
    call: &'a Type,
    reply: &'a Type,
    error: &'a Type,
    max_call: usize,
    max_reply: usize,
    idle: proc_macro2::TokenStream,
    tick: proc_macro2::TokenStream,
    version: u32,
    namespace: LitStr,
    kind: Option<u16>,
}

/// 默认 namespace 只取类型名最后一段：module 路径或写法变化不能改变实体身份，
/// 泛型实参、非 ASCII 名称无法得到稳定合法的 namespace，只能显式声明。
fn default_namespace(self_ty: &Type) -> syn::Result<LitStr> {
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

fn validate_impl(input: &ItemImpl) -> syn::Result<()> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[resident] requires a non-generic impl block",
        ));
    }
    let Some((_, path, _)) = &input.trait_ else {
        return Err(syn::Error::new_spanned(
            input,
            "#[resident] must be applied to `impl Resident for Type { .. }`",
        ));
    };
    match path.segments.last() {
        Some(segment) if segment.ident == "Resident" => Ok(()),
        _ => Err(syn::Error::new_spanned(
            path,
            "#[resident] must be applied to an `impl Resident for Type` block",
        )),
    }
}

fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("namespace") {
            set_once(
                "resident",
                &mut arguments.namespace,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("call") {
            set_once(
                "resident",
                &mut arguments.call,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("reply") {
            set_once(
                "resident",
                &mut arguments.reply,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("error") {
            set_once(
                "resident",
                &mut arguments.error,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("max_call") {
            set_once(
                "resident",
                &mut arguments.max_call,
                parse_integer("resident", &meta)?,
                &meta,
            )
        } else if meta.path.is_ident("max_reply") {
            set_once(
                "resident",
                &mut arguments.max_reply,
                parse_integer("resident", &meta)?,
                &meta,
            )
        } else if meta.path.is_ident("idle") {
            set_once(
                "resident",
                &mut arguments.idle,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("tick") {
            set_once(
                "resident",
                &mut arguments.tick,
                meta.value()?.parse()?,
                &meta,
            )
        } else if meta.path.is_ident("version") {
            set_once(
                "resident",
                &mut arguments.version,
                parse_version("resident", &meta)?,
                &meta,
            )
        } else if meta.path.is_ident("kind") {
            set_once(
                "resident",
                &mut arguments.kind,
                parse_integer("resident", &meta)?,
                &meta,
            )
        } else {
            Err(meta.error("unsupported #[resident] argument"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(arguments)
}

fn missing(names: &str) -> TokenStream {
    syn::Error::new(
        proc_macro2::Span::call_site(),
        format!("#[resident] requires {names}"),
    )
    .to_compile_error()
    .into()
}

fn render(
    mut input: ItemImpl,
    resident: &proc_macro2::TokenStream,
    args: RenderArgs<'_>,
) -> proc_macro2::TokenStream {
    let RenderArgs {
        self_ty,
        call,
        reply,
        error,
        max_call,
        max_reply,
        idle,
        tick,
        version,
        namespace,
        kind,
    } = args;
    // KIND 只从 NAMESPACE 派生：namespace 才是实体类别的身份，把类型移到别的
    // module 不能悄悄改变 wire kind，否则滚动升级期间新旧进程互相 NotRegistered。
    let kind_expr = kind
        .map(|kind| quote!(#kind))
        .unwrap_or_else(|| quote!(#resident::__resident_kind_of(#namespace)));
    let generated: ItemImpl = syn::parse_quote! {
        impl #resident::Resident for #self_ty {
            type Call = #call;
            type Reply = #reply;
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
    let mut items: Vec<ImplItem> = generated.items;
    items.append(&mut input.items);
    input.items = items;
    quote! {
        #input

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
    }
}
