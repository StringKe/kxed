# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。应用应使用 facade re-export 的 macro，不直接依赖本包。

展开使用 facade `Cargo.toml` 里的实际依赖名，依赖被 rename 后仍展开到同一公开 API。

## 五个 macro

| Macro | 作用 |
|---|---|
| `#[task(...)]` | 生成 Task 声明与 `submit` / `submit_at` / `submit_after` / `schedule_cron` 入口，注册 `TaskDeclaration` |
| `#[event(...)]` | 生成 `Event` 实现与 `EventCodecReg` 注册 |
| `#[on(T)]` | 把一个 async fn 注册为事件 `T` 的订阅者 |
| `#[dispatch(...)]` | 生成跨进程 dispatch 入口 |
| `#[resident(...)]` | 在业务手写的 `impl Resident for Type` 块上补齐关联常量并注册 `ResidentDecl` |

facade 的 `kxed::tokio::main` 与 `kxed::tokio::test` 也由本包实现：转发给 Tokio 的同名宏并补上 `crate = "kxed::tokio"`（facade 改名时用实际依赖名）。只依赖 `kxed`、没有 `use kxed::prelude::*` 的应用也能直接写 `#[kxed::tokio::main]`；调用方自己写了 `crate = ..` 时原样转发。

`kxed::prelude` 里的 `#[derive(Serialize, Deserialize)]` 也由本包实现，应用不必写 `#[serde(crate = "kxed::serde")]`，其余 `#[serde(..)]` 属性照常生效。`Serialize` 支持泛型与带生命周期的类型；`Deserialize` 不支持泛型类型，编译期报错，这类类型改用 `kxed::serde::Deserialize` 加 `#[serde(crate = "kxed::serde")]`。实现方式见 [`docs/DESIGN.md`](../../docs/DESIGN.md) 的 facade 一节。

## 参数

| Macro | 参数 |
|---|---|
| `#[task]` | `mode`、`output`、`error`、`child`、`max_input`、`max_result`、`kind`、`version`、`identity` |
| `#[event]` | `name`、`identity`、`version`，都可省 |
| `#[dispatch]` | `kind`、`version`、`identity`，都可省 |
| `#[resident]` | `namespace`、`call`、`reply`、`error`、`max_call`、`max_reply`、`idle`、`tick`、`version`、`kind` |

未知参数、重复参数和非法取值都在编译期报错，报错同时给出改法，例如缺少 `mode` 时提示 `add mode = "normal", "map" or "map_reduce"`。

## identity 与 Event 名字

`#[task]`、`#[dispatch]` 与 `#[event]` 的 identity 缺省是 `module_path!()` 与类型名或函数名拼接，`identity = ".."` 可显式固定。`#[resident]` 的 identity 是 `NAMESPACE`，与类型所在 module 无关。

| Macro | 移动 module 或改名的后果 |
|---|---|
| `#[task]` | 缺省 identity 变化，旧进程写下的持久记录不再被认领，派生 kind 也随之变化 |
| `#[dispatch]` | 请求帧携带 identity，滚动升级期新旧进程互相拒绝 |
| `#[event]` | 跨进程信封按 identity 匹配，新旧进程互相丢弃 |
| `#[resident]` | 不受影响 |

已上线的持久 Task 应写显式 identity，移动 module 后原记录才能继续被认领。显式 identity 同时固定派生 kind。

`#[event(name = "..")]` 指定 WebSocket 信封里的 `kind`，缺省是类型名。整个二进制内 kind 必须唯一：两个 module 里同名的 `#[event]` 类型会让 `EventPlugin` 在 build 阶段失败，错误给出两个 identity。

`name` 与 `identity` 都要求 1..=256 个可见 ASCII 字符，不含空白和控制字符，与 Task 注册期的 identity 校验一致。

## version 是 fail-closed 的

`#[task]`、`#[event]`、`#[dispatch]` 与 `#[resident]` 都接受 `version = N`，从 1 起算、缺省为 1，写 0 在编译期报错。

改动 Task 输入或结果、Event 字段、dispatch 参数或返回、Resident Call 或 Reply 形状时必须显式抬升。缺省值不会随定义变化自动抬升。各宏的 version 与 identity 一起判定，对不上直接拒绝而不是按旧版本尽力解析：

| Macro | 判定位置 | 不匹配的结果 |
|---|---|---|
| `#[task]` | Task 记录与 lookup 的 schema version | `TaskLookupError::SchemaMismatch` |
| `#[event]` | 跨进程 Event 信封 | 接收侧丢弃并计入 `kxed_event_version_mismatch_total{identity}` |
| `#[dispatch]` | dispatch 请求帧 | 调用方收到错误，不执行 handler |
| `#[resident]` | owner 侧 Resident 调用帧 | `ResidentCallError::NotRegistered` |

postcard 解码要求恰好用尽输入：对端在末尾追加字段而没有抬升 version 时，接收侧按解码失败拒绝，不丢掉尾部继续执行。

## wire 形状指纹

四个宏从声明的 token 计算一个 `u64` 指纹（FNV-1a 64），生成 `#[doc(hidden)]` 常量并登记到 `kxed_core::wire_shapes()`，条目为 surface、identity、version 与指纹：

| Macro | 常量 | 计入项 |
|---|---|---|
| `#[task]` | `<Type>::__KXED_TASK_SHAPE` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型，以及 `mode`、`output`、`error`、`child` |
| `#[event]` | `<Type>::__KXED_EVENT_SHAPE` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型 |
| `#[dispatch]` | 模块级 `__KXED_DISPATCH_SHAPE_{FN}` | 按序参数类型（不含参数名与 `AppCtx`）与返回类型 |
| `#[resident]` | `<Type>::__KXED_RESIDENT_SHAPE` | `call`、`reply`、`error` 三个类型 |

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
| `#[resident]` | `call`、`reply`、`error` |

已知类型是 `serde_json` 的 `Value`、`Map`、`Number`、`RawValue`，`toml` 的 `Value`、`Table`，`serde_yaml` 的 `Value`、`Mapping`、`Number`，以及 `ciborium::Value` 与 `rmpv::Value`。路径里要出现 crate 名，例如 `serde_json::Value`、`kxed::serde_json::Value`、`Vec<serde_json::Value>`；泛型参数、引用、元组、数组与切片里写出的类型逐层检查。

宏只看得到声明处的语法，下列写法识别不到，仍在运行时以编码或解码错误失败：

- 类型别名，例如 `type Json = serde_json::Value;`。
- `use serde_json::Value;` 之后只写 `Value`。
- 其他结构体的字段，例如参数类型 `Payload` 里有一个 `serde_json::Value` 字段。
- 泛型类型参数实例化成这类类型，以及 `#[serde(untagged)]`、`#[serde(tag = ..)]` 枚举这类同样依赖 `deserialize_any` 的自定义类型。
- 长度未知的序列。

## kind 的分配

`#[task]`、`#[dispatch]` 与 `#[resident]` 共用同一张 u16 kind 表。0..=31 是框架保留区间（`kxed_fabric::KIND_RESERVED`），显式写 `kind = N` 且 `N <= 31` 在编译期报错。本包不能依赖 Fabric，保留上限在宏里另存一份，facade 的 `macro_contract` 测试锁住两者一致。

`kind` 可以省略，由 identity 派生，取值落在 32..=65535。派生值是哈希，有生日碰撞：同一二进制里 50 个声明约 2% 概率碰撞，100 个约 7%，300 个约 50%。碰撞在 `App::start` 报错并指出两个声明，补救是给其中一个写 `kind = N`，或写 `identity = ".."` 换一个派生值。显式 `kind = N` 只固定 kind，不能保持 identity 兼容。

## AppCtx 参数

`#[on(T)]` handler 可选第二个参数 `AppCtx`：`async fn handler(event: T, ctx: AppCtx)`，取自 `EventPlugin` 所在的 `AppState`。

`#[dispatch]` 函数可以有一个 `AppCtx` 参数（按类型路径最后一段识别，类型别名识别不到）。它不进入 wire payload，也不出现在生成的公开签名里，调用方不传；执行侧在所在进程取得，本机执行与远端执行一致。

## dispatch 生成代码

`#[dispatch]` 生成的公开入口只保留 `doc`、`deprecated`、`must_use` 与 lint 属性，其余属性作用于执行函数体。`#[tracing::instrument]` 未写 `name` 时，span 名补为原函数名，本机与远端执行一致。

远端已执行、应答却解不开时返回 502 `dispatch reply undecodable`：handler 已经执行，调用方不应盲目重试。

API 文档：https://docs.rs/kxed-macros
