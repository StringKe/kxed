use crate::support::facade_path;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenTree};
use quote::{format_ident, quote};
use syn::LitStr;

/// Tokio 的 `main`/`test` 缺省按调用点的 `tokio` 名字展开，只依赖 kxed 的应用没有这个名字；
/// 这里转发给 Tokio 原宏并补上 `crate = "<facade>::tokio"`，调用方已写 `crate` 时原样转发。
pub(crate) fn expand(attr: TokenStream, item: TokenStream, entry: &str) -> TokenStream {
    let facade = match facade_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let kxed = &facade.tokens;
    let target = format_ident!("__{entry}");
    let attr = proc_macro2::TokenStream::from(attr);
    let item = proc_macro2::TokenStream::from(item);
    let args = if names_crate(&attr) {
        attr
    } else {
        let tokio = LitStr::new(&format!("{}::tokio", facade.root), Span::call_site());
        let separator = match attr.clone().into_iter().last() {
            None => quote!(),
            Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => quote!(),
            Some(_) => quote!(,),
        };
        quote!(#attr #separator crate = #tokio)
    };
    quote!(#[#kxed::tokio::#target(#args)] #item).into()
}

/// `#[kxed::main] async fn main() -> kxed::Result<()>`：运行时由 facade 的 `run_main` 建立与关闭，命令行交给 `App::run` 分发，退出码由 `exit_code` 统一给出，应用只有这一种入口写法；返回类型由 `exit_code` 的签名在类型检查时约束。
pub(crate) fn expand_main(attr: TokenStream, item: TokenStream) -> TokenStream {
    let facade = match facade_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let attr = proc_macro2::TokenStream::from(attr);
    if !attr.is_empty() {
        return syn::Error::new_spanned(
            attr,
            "#[kxed::main] takes no arguments; write #[kxed::main]",
        )
        .to_compile_error()
        .into();
    }
    let mut input = syn::parse_macro_input!(item as syn::ItemFn);
    let sig = &input.sig;
    if sig.asyncness.is_none() {
        return syn::Error::new_spanned(
            sig.fn_token,
            "#[kxed::main] requires `async fn main`; add `async`",
        )
        .to_compile_error()
        .into();
    }
    if !sig.inputs.is_empty()
        || !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
    {
        return syn::Error::new_spanned(sig, "#[kxed::main] requires `async fn main()` without parameters or generics; read configuration through App instead")
            .to_compile_error()
            .into();
    }
    if matches!(sig.output, syn::ReturnType::Default) {
        return syn::Error::new_spanned(
            sig,
            "#[kxed::main] requires `async fn main() -> kxed::Result<()>`; return the result of App::run",
        )
        .to_compile_error()
        .into();
    }
    let private = &facade.private;
    let kxed = &facade.tokens;
    let built = build_unix_secs();
    let output = &sig.output;
    let body = &input.block;
    let block: syn::Block = syn::parse_quote!({
        async fn __kxed_main() #output #body
        #private::record_argv(::std::env::args_os());
        #kxed::App::__record_build_generation(#built);
        #private::exit_code(#private::run_main(__kxed_main()))
    });
    input.sig.asyncness = None;
    input.sig.output = syn::parse_quote!(-> ::std::process::ExitCode);
    *input.block = block;
    quote!(#input).into()
}

/// 应用 crate 每次重新编译都会重新展开，构建时刻即缺省 Cron 代次；可复现构建优先读取 `SOURCE_DATE_EPOCH`（应设为提交时间）。
/// 若构建环境将 `SOURCE_DATE_EPOCH` 固定为早于下限的常量（导致跨次构建代次恒等而失去回退围栏），则回退取当前编译时刻。
fn build_unix_secs() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    build_generation(std::env::var("SOURCE_DATE_EPOCH").ok().as_deref(), now)
}

fn build_generation(source_date_epoch: Option<&str>, now: u64) -> u64 {
    source_date_epoch
        .and_then(|epoch| epoch.trim().parse().ok())
        .filter(|epoch| *epoch >= SOURCE_DATE_EPOCH_FLOOR)
        .unwrap_or(now)
}

/// 2026-01-01T00:00:00Z，早于它的 `SOURCE_DATE_EPOCH` 不可能是 kxed 应用的提交时间。
const SOURCE_DATE_EPOCH_FLOOR: u64 = 1_767_225_600;

fn names_crate(attr: &proc_macro2::TokenStream) -> bool {
    let mut previous_is_crate = false;
    for token in attr.clone() {
        match &token {
            TokenTree::Punct(punct) if previous_is_crate && punct.as_char() == '=' => return true,
            TokenTree::Ident(ident) => previous_is_crate = ident == "crate",
            _ => previous_is_crate = false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{build_generation, SOURCE_DATE_EPOCH_FLOOR};

    const NOW: u64 = 1_790_000_000;

    #[test]
    fn a_source_date_epoch_at_or_after_the_floor_is_the_generation() {
        let epoch = SOURCE_DATE_EPOCH_FLOOR.to_string();
        assert_eq!(build_generation(Some(&epoch), NOW), SOURCE_DATE_EPOCH_FLOOR);
        assert_eq!(build_generation(Some(" 1780000000\n"), NOW), 1_780_000_000);
    }

    #[test]
    fn a_fixed_epoch_before_the_floor_falls_back_to_the_compile_time() {
        assert_eq!(build_generation(Some("315532800"), NOW), NOW);
        assert_eq!(build_generation(Some("1"), NOW), NOW);
    }

    #[test]
    fn a_missing_or_unparsable_epoch_falls_back_to_the_compile_time() {
        assert_eq!(build_generation(None, NOW), NOW);
        assert_eq!(build_generation(Some("not-a-number"), NOW), NOW);
    }
}
