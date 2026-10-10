//! `#[resident]` 落在 `impl Resident for Type { .. }` 块上而不是 struct 上：
//! `Resident` 把元数据常量和 `activate` 放进同一个 trait，Rust 不
//! 允许拆成两个 `impl` 块，只能补齐业务手写块里缺的常量与消息分派。

mod args;
mod duration;

use crate::support::shape::{fingerprint, type_text};
use crate::support::{resident_path, CratePath};
use args::{default_name, parse_arguments};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{
    parse_macro_input, GenericArgument, ImplItem, ItemImpl, LitStr, PathArguments, ReturnType, Type,
};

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
    // 推断出的 `kxed::AppErr` 与缺省同一指纹，否则滚动升级时新旧进程互报形状不符。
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

/// 与 `#[task]` 同一守卫：结构体字段类型的泛型约束在 wfcheck 阶段失败，先于 `Resident::Error` 的约束报错；
/// 写成关联类型投影时 rustc 会下钻到 `dyn Error: Clone`，丢掉 `on_unimplemented`。
fn serializable_error(
    private: &proc_macro2::TokenStream,
    error: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    quote_spanned! {error.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "`{Self}` cannot be a Resident error: Resident errors cross processes and must be Serialize + Deserialize + Clone",
                label = "write `Result<Self, AppErr>` here, or derive Clone, Serialize and Deserialize on the error type",
                note = "`kxed::Result` boxes `dyn Error` and is only for `main`; `activate` returns `Result<Self, AppErr>` or its own error type with `#[derive(Clone, Serialize, Deserialize)]`; the following 3 E0277 errors about `Clone`, `Deserialize<'de>` and `Serialize` have the same cause"
            )]
            trait __KxedResidentError {}
            #[diagnostic::do_not_recommend]
            impl<E> __KxedResidentError for E
            where
                E: #private::__serde::Serialize
                    + #private::__serde::de::DeserializeOwned
                    + ::core::clone::Clone,
            {
            }
            #[allow(dead_code)]
            struct __KxedResidentErrorChecked<E: __KxedResidentError>(E);
            #[allow(dead_code)]
            struct __KxedResidentErrorGuard(__KxedResidentErrorChecked<#error>);
        };
    }
}

/// 探针在 impl 块外的 `const` 里展开，`Result<Self>` 里的 `Self` 要换成实现类型。
fn replace_self(tokens: proc_macro2::TokenStream, self_ty: &Type) -> proc_macro2::TokenStream {
    use proc_macro2::{Group, TokenTree};
    tokens
        .into_iter()
        .flat_map(|tree| -> proc_macro2::TokenStream {
            match tree {
                TokenTree::Ident(ident) if ident == "Self" => {
                    quote_spanned!(ident.span()=> #self_ty)
                }
                TokenTree::Group(group) => {
                    let mut replaced =
                        Group::new(group.delimiter(), replace_self(group.stream(), self_ty));
                    replaced.set_span(group.span());
                    TokenTree::Group(replaced).into()
                }
                other => other.into(),
            }
        })
        .collect()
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

enum ActivateError {
    Concrete(Type),
    /// `Result<Self>` 这类单参数别名：错误类型留给展开处按别名解析。
    Alias(Type),
    Default,
}

/// 没写 `error = ..` 时与 `#[task]` 一样从签名取错误类型：`async fn activate` 返回 `Result<Self, E>` 的 `E`，
/// 单参数别名取别名里的错误类型；`E` 引用 `Self` 或返回 `impl Future` 时签名里没有具体类型，按缺省 `AppErr`。
fn activate_error(input: &ItemImpl) -> ActivateError {
    let activate = input.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == "activate" => Some(function),
        _ => None,
    });
    let Some(ReturnType::Type(_, ty)) = activate.map(|function| &function.sig.output) else {
        return ActivateError::Default;
    };
    let Type::Path(path) = &**ty else {
        return ActivateError::Default;
    };
    let Some(segment) = path.path.segments.last() else {
        return ActivateError::Default;
    };
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return ActivateError::Default;
    };
    if segment.ident != "Result" {
        return ActivateError::Default;
    }
    match (arguments.args.len(), arguments.args.iter().nth(1)) {
        (1, _) => ActivateError::Alias((**ty).clone()),
        (2, Some(GenericArgument::Type(error))) if !refers_to_self(error) => {
            ActivateError::Concrete(error.clone())
        }
        _ => ActivateError::Default,
    }
}

/// `Self::Error` 与 `<Self as Resident>::Error` 都会让生成的 `type Error` 引用自身。
fn refers_to_self(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    match &path.qself {
        Some(qself) => refers_to_self(&qself.ty),
        None => path
            .path
            .segments
            .first()
            .is_some_and(|segment| segment.ident == "Self"),
    }
}

fn is_app_err(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "AppErr" && segment.arguments.is_none())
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
    // KEY 只从名字派生：名字才是实体类别的身份，把类型移到别的
    // module 不能悄悄改变键，否则滚动升级期间新旧进程互相 NotRegistered。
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
            #private::ResidentDecl {
                key: <#self_ty as #private::Resident>::KEY,
                name: <#self_ty as #private::Resident>::NAME,
                // 重复 key / 名字的启动期错误只有类型路径能定位到具体
                // 声明：省略 name 的同名类型两条记录其余字段完全相同。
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
