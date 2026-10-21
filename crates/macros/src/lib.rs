#![cfg_attr(docsrs, feature(doc_cfg))]

use proc_macro::TokenStream;

mod expand;
mod support;

/// 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上：mode 取自 trait 名，
/// output 与 error 取自 `run`、`map` 或 `reduce` 的返回类型，生成 `TaskSpec` 并注册声明。
#[proc_macro_attribute]
pub fn task(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::task(attr, item)
}

/// 生成 `Event` 实现与注册；`name` 同时是跨进程声明名与 WebSocket 信封的 kind，缺省取类型名。
#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::event(attr, item)
}

/// 订阅事件：缺省只在 emit 所在进程执行一次，`every_process` 每个进程各一次，`durable` 由 `ctx.emit` 接纳的持久 Task 执行。
#[proc_macro_attribute]
pub fn on(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::on(attr, item)
}

/// 生成跨进程 dispatch 入口；`name` 缺省取函数名，改函数名时写 `name = "旧名"` 保持已部署进程互通。
#[proc_macro_attribute]
pub fn dispatch(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::dispatch(attr, item)
}

/// 在业务手写的 `impl Resident for Type { .. }` 块上补齐名字、键、字节上限、`IDLE_TIMEOUT` 与消息分派，并注册 `ResidentRegistration`。
#[proc_macro_attribute]
pub fn resident(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::resident(attr, item)
}

/// 标在 `impl Handles<Message> for Type { .. }` 上：登记消息名与处理函数，并实现 `Handles` 要求的 `HandlesAttribute`。
#[proc_macro_attribute]
pub fn handles(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::handles(attr, item)
}

/// 应用入口 `#[kxed::main] async fn main() -> kxed::Result<()>`，运行时的建立与停机由 facade 负责。
#[proc_macro_attribute]
pub fn main(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::main(attr, item)
}

/// facade prelude 的 `Serialize` derive，等价于 serde derive 加 `#[serde(crate = "kxed::serde")]`；
/// 支持泛型类型（类型参数加 `Serialize` 约束），接受全部 `#[serde(..)]` 属性。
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
/// `status` 另生成保留分类的 `From<E> for AppErr`，`message` 另生成 `Display` 与 `Error`，`transparent, from` 委托唯一字段并生成 `From`；
/// `class = indeterminate, after_side_effect` 生成 `From<SideEffectFailure>`，副作用之后写 `.after_side_effect()?`。
#[proc_macro_derive(CallFailure, attributes(call_failure))]
pub fn derive_call_failure(item: TokenStream) -> TokenStream {
    expand::call_failure(item)
}

/// 运维命令：`#[command(name = "orders retry")]` 给出路径，可加 `offline`、`destructive`、`owners = [P, ..]`，`about`/`long_about` 覆盖取自 rustdoc 的说明；
/// 无 `long`/`short` 的非 bool 字段是位置参数，`bool` 是 flag；`#[arg]` 接受 `long`、`short`、`default`、`range = 1..=N`、`help`、`value_name`、`required`、`conflicts_with`、`requires`。
#[proc_macro_derive(Command, attributes(command, arg))]
pub fn derive_command(item: TokenStream) -> TokenStream {
    expand::command(item)
}

/// 配置 section：namespace 缺省取类型名去掉 `Config` 后缀的 snake_case，字段写 `#[config(default = ..)]` 给缺省值，没写的字段必填；
/// 结构体上可写 `#[config(namespace = "..", check = f, owners = [Plugin], cluster_consistent = ["key"])]`，`f(&Self) -> Result<(), String>`；
/// 类型含 `Secret`/`SecretString` 的字段与 `#[config(secret)]` 字段登记为 secret，嵌套结构体里的写 `secret_keys = ["provider.api_key"]`，`config show` 不显示原值。
#[proc_macro_derive(ConfigSection, attributes(config))]
pub fn derive_config_section(item: TokenStream) -> TokenStream {
    expand::config_section(item)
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
