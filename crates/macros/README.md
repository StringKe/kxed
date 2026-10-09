# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。应用应使用 facade re-export 的 macro，不直接依赖本包。

展开使用 facade `Cargo.toml` 里的实际依赖名，依赖被 rename 后仍展开到同一公开 API。注册表、编解码函数与键派生这类展开入口经 facade 时走 `kxed::__private`，不出现在 `kxed::` 根路径与能力分组模块里；直接依赖 capability crate 时仍走该 crate 的根路径。

## 六个 macro

| Macro | 作用 |
|---|---|
| `#[task(...)]` | 生成 `TaskSpec` 并注册 `TaskDeclaration`；提交走上下文上的 `AppCtxTasks` |
| `#[event(...)]` | 生成 `Event` 实现与 `EventCodecReg` 注册 |
| `#[on(T)]`、`#[on(T, once)]`、`#[on(T, durable)]` | 把一个 async fn 注册为事件 `T` 的订阅者；`once` 只在 emit 所在进程执行，`durable` 只经 `emit_durable` 由持久 Task 执行 |
| `#[dispatch(...)]` | 生成跨进程 dispatch 入口 |
| `#[resident(...)]` | 在业务手写的 `impl Resident for Type` 块上补齐关联类型、常量与消息分派，注册 `ResidentDecl` |
| `#[handles]` | 落在 `impl Handles<Message> for Type` 上，把一种消息登记到这个 Resident |

facade 的 `kxed::tokio::main` 与 `kxed::tokio::test` 也由本包实现：转发给 Tokio 的同名宏并补上 `crate = "kxed::tokio"`（facade 改名时用实际依赖名）。只依赖 `kxed`、没有 `use kxed::prelude::*` 的应用也能直接写 `#[kxed::tokio::main]`；调用方自己写了 `crate = ..` 时原样转发。

`kxed::prelude` 里的 `#[derive(Serialize, Deserialize)]` 也由本包实现，应用不必写 `#[serde(crate = "kxed::serde")]`，其余 `#[serde(..)]` 属性照常生效。`Serialize` 支持泛型与带生命周期的类型；`Deserialize` 不支持泛型类型，编译期报错，这类类型改用 `kxed::serde::Deserialize` 加 `#[serde(crate = "kxed::serde")]`。实现方式见 [`docs/DESIGN.md`](../../docs/DESIGN.md) 的 facade 一节。

`#[derive(CallFailure)]`（`kxed::CallFailure`）为错误枚举生成 `CallFailure`：每个变体写 `#[call_failure(code = "..")]`，可加 `class = not_executed | indeterminate | settled`（缺省 `settled`）与只对 `settled` 有效的 `executed = false`；`may_have_executed()` 缺省按分类推导，`settled` 为真。`status = 404` 声明转成 `AppErr` 时的 4xx 或 5xx 状态码：任一变体写了它，derive 就生成 `From<E> for AppErr`（经 `app_err_of`，保留 code、`class()` 与 `may_have_executed()`），这时每个 `settled` 与 `indeterminate` 变体都要写；`not_executed` 固定为 503 不用写，其余分类写 503 编译失败。只有 `not_executed` 与 `transparent` 变体的枚举没有变体写 `status`，不生成转换，要生成时给一个 `not_executed` 变体显式写 `status = 503`；不写的枚举可以手写转换而不冲突。`message = "sku {0} is not in the catalog"` 声明文案：任一变体写了它，derive 就生成 `Display` 与 `std::error::Error`，这时每个非 `transparent` 变体都要写，`{name}` 取命名字段，`{0}` 取元组字段；都不写时 `Display`、`Error` 与到 `AppErr` 的转换由应用实现。`#[call_failure(transparent)]` 把 code、分类、文案、`source()` 与到 `AppErr` 的转换都委托给唯一字段，加 `from` 再生成 `From<字段类型>`。展开先找直接依赖的 `kxed-core`，找不到再用 facade。属性表见 [SPEC 第 7.8 节](../../docs/SPEC.md#78-result-dispatch)。

## 参数

| Macro | 参数 |
|---|---|
| `#[task]` | `mode`、`output`、`error`、`child`、`max_input`、`max_result`、`version`、`identity`、`aliases`、`dead_letter`、`priority`、`queue`、`retry`，都可省 |
| `#[event]` | `name`、`identity`、`version`，都可省 |
| `#[on]` | 事件类型路径，可选 `once` 或 `durable`；`durable` 订阅者另可写 `identity = ".."` 固定持久身份、`aliases = [".."]` 接回旧名 |
| `#[dispatch]` | `version`、`identity`，都可省 |
| `#[resident]` | `max_call`、`max_reply`、`namespace`、`error`、`idle`、`tick`、`version`，都可省；`max_call` 与 `max_reply` 省略时各为 16 KiB，与 `#[task]` 的 `max_input`、`max_result` 缺省一致 |
| `#[handles]` | 可选 `message = "Name"` 固定消息名 |

`#[task]` 的缺省值：

| 参数 | 省略时 |
|---|---|
| `mode` | 没有 `child` 为 `normal`；只有 `child` 为 `map`；`child` 与 `output` 都有为 `map_reduce` |
| `error` | `AppErr` |
| `output` | `normal` 为 `()`；`map` 固定为 `MapReport`；`map_reduce` 必须写 |
| `max_input`、`max_result` | `kxed::limits::DEFAULT_TASK_INPUT_BYTES`、`kxed::limits::DEFAULT_TASK_RESULT_BYTES`，都是 16 KiB |
| `aliases` | 无；写 `aliases = ["old::Name"]` 时新声明领取旧 identity 的未结束记录，别名与新声明同 `version` |
| `dead_letter` | 不进死信；写上时只接受 normal 模式，需要持久存储 |
| `priority` | `"normal"`，可选 `"high"`、`"low"` |
| `queue` | `default`；名字为 1..=64 字节的 ASCII 字母、数字、`-`、`_` 或 `.`，只接受 normal 模式，未在 `tasks.queues` 配置的队列在注册时失败 |
| `retry` | `"none"`；`"at_least_once"` 让没有调用 `TaskOptions::with_retry` 的提交与 Cron occurrence 使用 `RetryPolicy::at_least_once()`，提交仍要带幂等键；被重试的错误类型必须实现 `CallFailure`，normal 检查自己的 `error`，map 与 map_reduce 检查 child 的错误类型 |

最简写法是 `#[task] struct SendEmail { .. }`。省略参数与显式写出缺省值的形状指纹相同；`aliases`、`dead_letter`、`priority`、`queue`、`retry` 不进入形状指纹。`error` 的类型实现了 `CallFailure`（包括缺省的 `AppErr`）时，宏生成 `TaskSpec::call_failure`，`NormalTask::should_retry` 的默认实现据此不重试 `Settled` 错误，与 `#[on(E, durable)]` 同一口径。

最简 Resident 写法是 `#[resident] impl Resident for Room { .. }`，只实现 `activate`。`#[resident]` 的 `error` 省略时是 `AppErr`。`#[handles]` 实现的 `HandlesRegistered` 只在 `kxed::__private` 里，facade 用户不手写它。旧的 `messages`、`call`、`reply` 参数编译失败，报错指向 `#[handles]`；`impl Handles<M>` 漏写 `#[handles]` 时编译失败，首个报错是 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``；`call`、`call_until` 或 `notify` 传入未登记的消息时报 E0277 `` `T` does not handle `M` ``，补 `#[kxed::handles] impl Handles<M> for T`；同一条报错里 rustc 自带的 `help: remove the .await` 不能照做，去掉 `.await` 能编译但调用不会发出。

`#[on]` 的函数是 `async fn handler(event: E)` 或 `async fn handler(ctx: &AppCtx, event: E)`，返回 `()` 或 `Result<(), E2>`；`Err` 记为一次失败的投递。`#[on(E, durable)]` 的 `E2` 必须实现 `CallFailure`，没有实现时编译失败，E0277 指向返回类型，首行是 `` `E2` does not implement `CallFailure`, so its failure class is unknown ``，标签是 `` `E2` has no failure class ``，note 提示给错误枚举加 `#[derive(kxed::CallFailure)]` 或改返回 `AppErr`；`Settled` 直接进死信，其余分类与没有记录分类的 `AppErr` 5xx 按退避重试。签名不符时报 ``#[on(Notice)] handler takes an optional `&AppCtx` and the event``，其中 `Notice` 代表事件类型。

未知参数、重复参数和非法取值都在编译期报错，报错首行写出宏名并给出改法，例如 map 模式缺少 `child` 时提示 `child = MyChild`，`#[on]` 未知参数时列出可用参数，`#[on]` 的 `once` 与 `durable` 同写时说明二者各自的投递方式，重复参数时提示只保留一个。

E0277 类报错（漏写 `#[kxed::task]`、漏写 `#[kxed::handles]`、调用未登记的 Resident 消息、durable 订阅或 `#[task(retry = "at_least_once")]` 的错误类型没有实现 `CallFailure`）由 trait 的 `on_unimplemented` 给出首行、标签与 note，改法以这几行为准。之后几行是 rustc 自动附加的信息，宏控制不了：`help: the trait .. is not implemented` 与 `required by a bound in ..` 会写出内部 crate 路径（如 `kxed_resident::HandlesRegistered<Ping>`）、capability 源码里的 bound 与 rustc 生成的名字（如 `AppCtxTasks::submit::{anon_assoc#0}`）；`CallFailure` 报错还会列出依赖图里其他实现了它的类型（如 `AuthError`、`CronControlError`），其中与应用相关的只有 `AppErr`。这些行可以忽略。

## identity 与 Event 名字

`#[task]`、`#[dispatch]`、`#[event]` 与 `#[on(E, durable)]` 的 identity 缺省是 `<crate 名>::类型名或函数名`（crate 名取 `CARGO_CRATE_NAME`），`identity = ".."` 可显式固定。移动同一 crate 内的 module 不改变缺省 identity；`#[resident]` 的 identity 是 `NAMESPACE`，缺省取类型名，与 crate 和 module 都无关；`#[handles]` 的消息名缺省取消息类型名的最后一段。

| Macro | 改 crate 名或类型名、函数名的后果 |
|---|---|
| `#[task]` | 缺省 identity 变化，旧进程写下的持久记录不再被认领；用 `aliases` 让新声明认领旧 identity |
| `#[dispatch]` | 请求帧携带 identity 派生的键，滚动升级期新旧进程互相拒绝 |
| `#[event]` | 跨进程信封按 identity 匹配，新旧进程互相丢弃 |
| `#[resident]` | 不受影响；改消息类型名等于换一种消息，旧 owner 按 `NotRegistered` 拒绝 |

同一 package 的 lib、bin 与集成测试是不同的 crate 名，已上线的持久 Task 仍建议写显式 identity。同一 crate 不同 module 里同名的两个声明启动失败，错误写出两处声明的 `module_path::名字`（`TaskDeclaration`、`DispatchReg`、`EventCodecReg` 的 `source` 字段），给其中一条写显式 `identity` 即可。

`#[event(name = "..")]` 指定 WebSocket 信封里的 `kind`，缺省是类型名。整个二进制内 kind 必须唯一：两个 module 里同名的 `#[event]` 类型会让 `EventPlugin` 在 build 阶段失败，错误给出两个 identity。

`name` 与 `identity` 都要求 1..=256 个可见 ASCII 字符，不含空白和控制字符，与 Task 注册期的 identity 校验一致。

## version 是 fail-closed 的

`#[task]`、`#[event]`、`#[dispatch]` 与 `#[resident]` 都接受 `version = N`，从 1 起算、缺省为 1，写 0 在编译期报错。

改动 Task 输入或结果、Event 字段、dispatch 参数或返回、Resident 错误类型时必须显式抬升。缺省值不会随定义变化自动抬升。各宏的 version 与 identity 一起判定，对不上直接拒绝而不是按旧版本尽力解析：

| Macro | 判定位置 | 不匹配的结果 |
|---|---|---|
| `#[task]` | Task 记录与 lookup 的 schema version | `TaskLookupError::SchemaMismatch` |
| `#[event]` | 跨进程 Event 信封 | 接收侧丢弃并计入 `kxed_event_version_mismatch_total{identity}` |
| `#[dispatch]` | dispatch 请求帧 | 调用方收到错误，不执行 handler |
| `#[resident]` | owner 侧 Resident 调用帧 | `ResidentCallError::NotRegistered` |

postcard 解码要求恰好用尽输入：对端在末尾追加字段而没有抬升 version 时，接收侧按解码失败拒绝，不丢掉尾部继续执行。

## wire 键

`#[task]`、`#[dispatch]`、`#[resident]` 与 `#[handles]` 不接受 `kind`，写了编译失败，报错按宏给出保留旧键的写法：`#[task]` 用 `aliases = ["old::Name"]`，`#[dispatch]` 用 `identity = "old::name"` 固定改名前的 identity，`#[resident]` 用 `namespace = "OldName"` 固定改名前的 namespace（换 namespace 等于换一类实体）。wire 上用 identity 派生的 64 位键（`kxed_core::key_of`）区分声明：Task 存储的 kind 列按位存这个键，Redis 按十进制文本存；全部 dispatch 函数共用一个 wire kind，帧头带 8 字节 little-endian 键。两条声明的键相同时 `App::start` 报错并给出两处声明，补救是给其中一条换 identity。

## wire 形状指纹

宏从声明的 token 计算一个 `u64` 指纹（FNV-1a 64），生成 `#[doc(hidden)]` 常量并登记到 `kxed_core::wire_shapes()`，条目为 surface、identity、version 与指纹：

| Macro | 常量 | 计入项 |
|---|---|---|
| `#[task]` | `<Type>::__KXED_TASK_SHAPE` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型，以及 `mode`、`output`、`error`、`child` |
| `#[event]` | `<Type>::__KXED_EVENT_SHAPE` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型 |
| `#[dispatch]` | 模块级 `__KXED_DISPATCH_SHAPE_{FN}` | 按序参数类型（不含参数名与首参上下文）与返回类型 |
| `#[resident]` | `<Type>::__KXED_RESIDENT_SHAPE` | `error` 类型 |
| `#[handles]` | 每种消息一项 | 消息类型与 reply 类型 |

同一 surface、identity 与 version 而指纹不同，说明改了形状却没有抬升 version。指纹由 Fabric 握手后交换比对。

doc 注释、可见性与非 serde 属性不计入。宏只看得到声明处的 token，边界如下：

- 嵌套类型内部的变化看不到：字段类型 `Inner` 的字段变了，外层指纹不变。
- 类型别名展开前后不同，`Vec<u8>` 与 `std::vec::Vec<u8>` 也被视为不同形状。
- 改字段名算形状变化，需要抬升 version。字段名是 Event JSON 协议的一部分，同类型字段换序也只有带字段名才看得出。

## postcard 不支持的写法

`#[event]` 与 `#[task]` 结构体字段上的 `#[serde(flatten)]` 和 `#[serde(skip_serializing_if = ..)]` 在编译期报错：postcard 不支持长度未知的 map，且按位置解码，省略字段会让后续字段错位。

postcard 不自描述，靠 `deserialize_any` 解码的动态值类型能编码，对端却解不开。下列位置直接写出这类已知类型时在编译期报错：

| Macro | 检查的类型 |
|---|---|
| `#[task]` | 结构体字段、`output`、`error` |
| `#[event]` | 结构体字段 |
| `#[dispatch]` | 参数类型与返回类型 |
| `#[resident]`、`#[handles]` | `error`、消息与 reply 类型 |

已知类型是 `serde_json` 的 `Value`、`Map`、`Number`、`RawValue`，`toml` 的 `Value`、`Table`，`serde_yaml` 的 `Value`、`Mapping`、`Number`，以及 `ciborium::Value` 与 `rmpv::Value`。路径里要出现 crate 名，例如 `serde_json::Value`、`kxed::serde_json::Value`、`Vec<serde_json::Value>`；泛型参数、引用、元组、数组与切片里写出的类型逐层检查。

宏只看得到声明处的语法，下列写法识别不到，仍在运行时以编码或解码错误失败：

- 类型别名，例如 `type Json = serde_json::Value;`。
- `use serde_json::Value;` 之后只写 `Value`。
- 其他结构体的字段，例如参数类型 `Payload` 里有一个 `serde_json::Value` 字段。
- 泛型类型参数实例化成这类类型，以及 `#[serde(untagged)]`、`#[serde(tag = ..)]` 枚举这类同样依赖 `deserialize_any` 的自定义类型。
- 长度未知的序列。

## 上下文参数

`#[dispatch]` 函数的首参必须是上下文 `ctx: &AppCtx`（参数名任意，类型路径可带前缀如 `&kxed::AppCtx`，末段必须是 `AppCtx`，类型别名不被接受）。生成的公开函数首参是 `&impl AsRef<AppCtx>`（`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都可以直接传），其余参数与返回类型与声明一致，调用写 `f(&ctx, a, b)`；首参是 `impl Trait`，不能取 fn 指针或写 turbofish。调用方传入的上下文决定选路与 deadline，函数体内的首参是执行进程的上下文；它不进入 wire payload。缺首参时编译失败，报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`；首参按值传递、是 `&mut`、类型别名或末段不是 `AppCtx` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the type path must end in `AppCtx`, a type alias is not accepted``。函数的错误类型需要 `From<kxed::DispatchError>`。

`#[on(T)]` 的可选上下文参数是第一个参数 `ctx: &AppCtx`，取自 `EventPlugin` 所在的 `AppState`；类型路径可带前缀如 `&kxed::AppCtx`，末段必须是 `AppCtx`，按值写 `AppCtx` 或用类型别名都编译失败。`#[on(T, once)]` 生成的 `EventOn` 带 `delivery: OnDelivery::Once`，只接收 emit 所在进程的本地派发；`#[on(T, durable)]` 带 `OnDelivery::Durable`，普通 `emit` 不执行它；持久身份是 `identity = ".."`，缺省为 `<crate 名>::函数名`，另登记 `DurableOnName` 供投递记录找回订阅者，匹配顺序与重名规则见 [SPEC 第 7.9 节](../../docs/SPEC.md#79-event)。

## dispatch 生成代码

`#[dispatch]` 生成的公开入口只保留 `doc`、`deprecated`、`must_use` 与 lint 属性，其余属性作用于执行函数体。`#[tracing::instrument]` 未写 `name` 时，span 名补为原函数名，本机与远端执行一致。

远端已执行、应答却解不开时返回 502，code `dispatch_reply_undecodable`：handler 已经执行，调用方不应盲目重试。

API 文档在本地用 `cargo doc --locked -p kxed-macros --open` 生成。
