#![cfg_attr(docsrs, feature(doc_cfg))]

use proc_macro::TokenStream;

mod expand;
mod support;

#[proc_macro_attribute]
pub fn task(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::task(attr, item)
}

/// 生成 `Event` 实现与 `EventCodecReg` 注册，`version` 来自 `#[event(version = N)]`，
/// 从 1 起算、缺省为 1。改动字段形状必须显式抬升：跨进程 wire 按 identity + version
/// fail-closed，缺省值不会随定义变化自动抬升，注册入口也不接受 0。
#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::event(attr, item)
}

#[proc_macro_attribute]
pub fn on(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::on(attr, item)
}

/// 生成跨进程 dispatch 入口。`#[dispatch(version = N, identity = "..")]` 都可省，
/// `version` 从 1 起算、缺省为 1，改动参数或返回形状时必须显式抬升；接收侧按
/// identity + version fail-closed，对不上直接拒绝而不是错解 payload。
#[proc_macro_attribute]
pub fn dispatch(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::dispatch(attr, item)
}

/// 在业务手写的 `impl Resident for Type { .. }` 块上补齐 `NAMESPACE`、
/// `KEY`、`VERSION`、字节上限、`IDLE_TIMEOUT` 与消息分派，并注册 `ResidentDecl`。
#[proc_macro_attribute]
pub fn resident(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::resident(attr, item)
}

/// 标在 `impl Handles<Message> for Type { .. }` 上：登记消息键与处理函数，检查消息与 reply 不是自描述类型，并实现 `Handles` 要求的 `HandlesRegistered`。
#[proc_macro_attribute]
pub fn handles(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::handles(attr, item)
}

/// facade prelude 的 `Serialize` derive，等价于 serde derive 加 `#[serde(crate = "kxed::serde")]`；
/// 不支持泛型类型，接受全部 `#[serde(..)]` 属性。
#[proc_macro_derive(Serialize, attributes(serde))]
pub fn derive_serialize(item: TokenStream) -> TokenStream {
    expand::serde_derive(item, expand::SerdeDirection::Serialize)
}

/// facade prelude 的 `Deserialize` derive，规则同 [`derive_serialize`]。
#[proc_macro_derive(Deserialize, attributes(serde))]
pub fn derive_deserialize(item: TokenStream) -> TokenStream {
    expand::serde_derive(item, expand::SerdeDirection::Deserialize)
}

/// 按变体声明业务错误的 `CallFailure`：`#[call_failure(code = "..", class = settled, status = 422, message = "..")]`；
/// 写了 `status` 另生成保留分类的 `From<E> for AppErr`，写了 `message` 另生成 `Display` 与 `Error`；
/// `#[call_failure(transparent, from)]` 委托唯一字段（如 `DispatchError`）并生成 `From`。
#[proc_macro_derive(CallFailure, attributes(call_failure))]
pub fn derive_call_failure(item: TokenStream) -> TokenStream {
    expand::call_failure(item)
}

/// facade 以 `kxed::tokio::main` 导出；转发给 Tokio 的 `main` 并指定 `crate = "kxed::tokio"`。
#[proc_macro_attribute]
pub fn tokio_main(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::runtime_entry(attr, item, "main")
}

/// facade 以 `kxed::tokio::test` 导出；转发给 Tokio 的 `test` 并指定 `crate = "kxed::tokio"`。
#[proc_macro_attribute]
pub fn tokio_test(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::runtime_entry(attr, item, "test")
}
