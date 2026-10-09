# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。应用使用 facade 再导出的宏，不直接依赖本包。

展开使用 facade `Cargo.toml` 里的实际依赖名，依赖被 rename 后仍展开到同一公开 API。注册表、编解码函数与键派生这类展开入口经 facade 时走 `kxed::__private`，不出现在 `kxed::` 根路径与主题模块里；直接依赖 capability crate 或 `kxed-core` 时走该 crate 的根路径。

## 宏一览

| 宏 | 作用 |
|---|---|
| `#[kxed::main]` | 应用入口 `async fn main()`，运行时的建立与停机由 facade 负责 |
| `#[task(...)]` | 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上，生成 `TaskSpec` 并注册声明 |
| `#[event(...)]` | 生成 `Event` 实现与注册 |
| `#[on(E)]`、`#[on(E, every_process)]`、`#[on(E, durable)]` | 把一个 async fn 注册为事件 `E` 的订阅者 |
| `#[dispatch(...)]` | 生成跨进程 dispatch 入口 |
| `#[resident(...)]` | 在业务手写的 `impl Resident for Type` 块上补齐关联类型、常量与消息分派，注册 `ResidentDecl` |
| `#[handles]` | 写在 `impl Handles<Message> for Type` 上，把一种消息登记到这个 Resident |
| `#[derive(ConfigSection)]` | 生成配置 section 的 `ConfigSection` 实现与启动前检查登记 |
| `#[derive(CallFailure)]` | 按变体声明业务错误的 code、失败分类、状态码与文案 |
| `#[derive(Serialize, Deserialize)]` | prelude 里的 serde derive，不必写 `#[serde(crate = "kxed::serde")]` |

`kxed::tokio::main` 与 `kxed::tokio::test` 也由本包实现：转发给 Tokio 的同名宏并补上 `crate = "kxed::tokio"`，用于不经 `App` 的程序与测试；调用方自己写了 `crate = ..` 时原样转发。

## 参数

| 宏 | 参数，都可省 |
|---|---|
| `#[kxed::main]` | 不接受参数 |
| `#[task]` | `name`、`aliases`、`max_input`、`max_result`、`dead_letter`、`priority`、`queue`、`retry` |
| `#[event]` | `name` |
| `#[on]` | 事件类型路径必填；`every_process` 或 `durable`；`durable` 另可写 `name`、`aliases` |
| `#[dispatch]` | `name` |
| `#[resident]` | `name`、`error`、`max_call`、`max_reply`、`idle`、`tick` |
| `#[handles]` | `name` |

未知参数、重复参数和非法取值都在编译期报错，首行写出宏名并给出改法。旧参数 `identity`、`namespace`、`message` 报「改名为 `name`」，`version` 报「载荷自描述，新字段写 `#[serde(default)]`」，`kind` 报保留旧键的写法，`#[on]` 的 `once` 报「已是缺省，去掉」。

## `#[task]`

```rust
#[derive(Serialize, Deserialize)]
pub(crate) struct WordCount { text: String }

#[task]
impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> { .. }
}
```

| 项 | 来源 |
|---|---|
| mode | trait 名：`NormalTask`、`MapTask`、`MapReduceTask` |
| output | `run` 或 `reduce` 返回的 `Result<O, E>` 的 `O`；map 固定为 `MapReport` |
| error | `run`、`map` 或 `reduce` 返回的 `Result<O, E>` 的 `E`；写 `Result<O>`（如 `kxed::Result`）时为 `AppErr` |
| child | impl 块里的 `type Child = ..;` |

struct 自己 derive `Serialize` 与 `Deserialize`。在 struct 上写 `#[task]`，或在属性里写 `mode`、`output`、`error`、`child`，编译失败并说明这些项取自 impl 块。

| 参数 | 省略时 |
|---|---|
| `name` | 类型名，不带 crate 与 module 前缀 |
| `aliases` | 无；写 `aliases = ["OldName"]` 时新声明领取旧名字的未结束记录 |
| `max_input`、`max_result` | 协议上限 `kxed::limits::DEFAULT_TASK_INPUT_BYTES`、`DEFAULT_TASK_RESULT_BYTES`；写出的值只用来收紧 |
| `dead_letter` | 不进死信；只接受 normal，需要持久存储 |
| `priority` | `"normal"`，可选 `"high"`、`"low"` |
| `queue` | `default`；名字为 1..=64 字节的 ASCII 字母、数字、`-`、`_` 或 `.`，只接受 normal，声明过的队列自动存在 |
| `retry` | `"none"`；`"at_least_once"` 让提交点没有写 `.retry(..)` 的提交与 Cron occurrence 使用 `RetryPolicy::at_least_once()` |

`retry = "at_least_once"` 要求被重试的错误类型实现 `CallFailure`：normal 检查自己的 error，map 与 map_reduce 检查 child 的 error。没有实现时 E0277 写出 `required by a bound in RetryNeedsCallFailure`，改法是给错误枚举加 `#[derive(kxed::CallFailure)]` 或改用 `AppErr`。error 实现了 `CallFailure` 时宏生成 `TaskSpec::call_failure`，重试按它的 `class()` 判定。

## 名字

`#[task]`、`#[event]`、`#[dispatch]`、`#[resident]`、`#[handles]` 与 `#[on(E, durable)]` 的跨进程名字都叫 `name`，缺省取类型名或函数名（`#[handles]` 取消息类型名的最后一段），与 crate 名和 module 路径无关。名字要求 1..=256 个可见 ASCII 字符。`#[event]` 的名字同时是 WebSocket 信封的 kind。

两条声明同名时启动前失败，报错写出两处声明的 `module_path::名字`，给其中一条写 `name = ".."` 即可。改类型名或函数名会改变缺省名字：持久 Task 用 `aliases` 接回旧名字，durable 订阅用 `aliases`，其余声明写 `name = "旧名"`。框架内部的声明使用 `kxed.` 前缀，不与应用撞名。

wire 上用名字派生的 64 位键（`kxed_core::key_of`）区分声明，两条声明的键相同时 `App::start` 报错并给出两处声明。

## 载荷与形状指纹

业务载荷是自描述编码，兼容性只按 serde 规则判断：加字段写 `#[serde(default)]`，删字段直接兼容，改类型或加枚举变体在解码时明确失败，规则见 [SPEC 第 7.10 节](../../docs/SPEC.md)。声明不再有 `version`。

宏从声明的 token 计算一个 `u64` 指纹（FNV-1a 64），登记到 `kxed_core::wire_shapes()`，只用于指标与预检报告的诊断：

| 宏 | 计入项 |
|---|---|
| `#[task]` | mode、output、error、child |
| `#[event]` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型 |
| `#[dispatch]` | 按序参数类型（不含首参上下文）与返回类型 |
| `#[resident]` | error 类型 |
| `#[handles]` | 消息类型与 reply 类型 |

## `#[on]`

| 写法 | 执行 |
|---|---|
| `#[on(E)]` | 只在 emit 所在进程执行一次 |
| `#[on(E, every_process)]` | 每个进程各执行一次 |
| `#[on(E, durable)]` | 只经 `emit_durable` 由持久 Task 执行，至少一次 |

函数是 `async fn handler(event: E)` 或 `async fn handler(ctx: &AppCtx, event: E)`，返回 `()` 或 `Result<(), E2>`，`Err` 记为一次失败的投递。durable 订阅的首参也可以是 `&TaskCtx`，取得投递 Task 的上下文（例如 `ctx.delivery_key()`）；其他订阅写 `&TaskCtx` 编译失败。上下文类型路径的末段必须是 `AppCtx` 或 `TaskCtx`，类型别名不被接受。

durable 订阅的 `E2` 必须实现 `CallFailure`，没有实现时 E0277 指向返回类型，首行是 `` `E2` does not implement `CallFailure`, so its failure class is unknown ``；`Settled` 直接进死信，其余分类按退避重试。durable 订阅的名字缺省是函数名，另登记 `DurableOnName` 供投递记录找回订阅者，匹配规则见 [SPEC 第 7.9 节](../../docs/SPEC.md#79-event)。

## `#[derive(ConfigSection)]`

```rust
#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> { .. }
```

| 属性 | 含义 |
|---|---|
| 结构体 `namespace = ".."` | 缺省取类型名去掉 `Config` 后缀的 snake_case，`ChatConfig` 是 `chat` |
| 结构体 `check = f` | `f(&Self) -> Result<(), String>`，错误文案带上 namespace 报出 |
| 结构体 `owner = Plugin` | 读取这个 section 的 plugin，可重复写 |
| 结构体 `cluster_consistent = ["key"]` | 集群内所有进程必须取相同值的键 |
| 字段 `default = value` | 缺省值按字段类型做编译期检查，字符串字面量经 `From` 转换；字段上的 `serde(with)` 同样作用于缺省值 |

没写 `default` 的字段是必填项，`Option` 字段缺省为 `None`。键名是字段名，单个字段可用 `#[serde(rename = "..")]` 改名，`#[serde(rename_all)]` 编译失败。只依赖 `kxed-core` 的 plugin 经 core 再导出使用同一个 derive。

## `#[derive(CallFailure)]`

每个变体写 `#[call_failure(code = "..")]`，可加 `class = not_executed | indeterminate | settled`（缺省 `settled`）与只对 `settled` 有效的 `executed = false`；`may_have_executed()` 缺省按分类推导，`settled` 为真。`status = 404` 声明转成 `AppErr` 时的 4xx 或 5xx 状态码：任一变体写了它，derive 就生成 `From<E> for AppErr`（保留 code、`class()` 与 `may_have_executed()`），这时每个 `settled` 与 `indeterminate` 变体都要写；`not_executed` 固定为 503 不用写，其余分类写 503 编译失败。`message = "sku {0} is not in the catalog"` 声明文案：任一变体写了它，derive 就生成 `Display` 与 `std::error::Error`，这时每个非 `transparent` 变体都要写，`{name}` 取命名字段，`{0}` 取元组字段。`#[call_failure(transparent)]` 把 code、分类、文案、`source()` 与到 `AppErr` 的转换都委托给唯一字段，加 `from` 再生成 `From<字段类型>`。属性表见 [SPEC 第 7.8 节](../../docs/SPEC.md#78-result-dispatch)。

## `#[dispatch]`

函数的首参必须是上下文 `ctx: &AppCtx`（类型路径末段必须是 `AppCtx`，类型别名不被接受）。生成的公开函数首参是 `&impl AsRef<AppCtx>`，`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都可以直接传，调用写 `f(&ctx, a, b)`。调用方传入的上下文决定选路与 deadline，函数体内的首参是执行进程的上下文，它不进入 wire payload。函数的错误类型需要 `From<kxed::DispatchError>`。

生成的公开入口只保留 `doc`、`deprecated`、`must_use` 与 lint 属性，其余属性作用于执行函数体。`#[tracing::instrument]` 未写 `name` 时，span 名补为原函数名。远端已执行、应答却解不开时返回 502，code `dispatch_reply_undecodable`：handler 已经执行，调用方不应盲目重试。

## E0277 报错

漏写 `#[kxed::task]`、漏写 `#[kxed::handles]`、调用未登记的 Resident 消息、错误类型没有实现 `CallFailure` 这几类报错，由 trait 的 `on_unimplemented` 给出首行、标签与 note，改法以这几行为准。之后几行是 rustc 自动附加的信息：`required by a bound in ..` 会写出内部 crate 路径，`CallFailure` 报错还会列出依赖图里其他实现了它的类型，这些行可以忽略。同一条报错里 rustc 自带的 `help: remove the .await` 不能照做。

API 文档在本地用 `cargo doc --locked -p kxed-macros --open` 生成。
