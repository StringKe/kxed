# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。应用应使用 facade re-export 的 macro，不直接依赖本包。

展开使用 facade `Cargo.toml` 里的实际依赖名，依赖被 rename 后仍展开到同一公开 API。

## 六个 macro

| Macro | 作用 |
|---|---|
| `#[task(...)]` | 生成 Task 声明与 `submit` / `submit_at` / `submit_after` / `schedule_cron` 入口，注册 `TaskDeclaration` |
| `#[event(...)]` | 生成 `Event` 实现与 `EventCodecReg` 注册 |
| `#[on(T)]` | 把一个 async fn 注册为事件 `T` 的订阅者 |
| `#[dispatch(...)]` | 生成跨进程 dispatch 入口 |
| `#[resident(...)]` | 在业务手写的 `impl Resident for Type` 块上补齐关联常量并注册 `ResidentDecl` |
| `#[local]` | 意图标记，原样展开不生成任何代码，标注这个 handler 是进程本地的、刻意不做成 `#[dispatch]` |

`#[local]` 只做一件事：拒绝参数，然后原样返回被标注的 item（`expand/schedule.rs:4-9`）。它不改变编译产物，价值在于让「这个 handler 没有跨进程入口」是显式声明而不是遗漏。

## version 是 fail-closed 的

`#[task]`、`#[event]`、`#[dispatch]` 与 `#[resident]` 都接受 `version = N`，从 1 起算、缺省为 1，写 0 在编译期报错。

改动 Task 输入或结果、Event 字段、dispatch 参数或返回、Resident Call 或 Reply 形状时必须显式抬升。缺省值不会随定义变化自动抬升。各宏的 version 与 identity 一起判定，对不上直接拒绝而不是按旧版本尽力解析：

| Macro | 判定位置 | 不匹配的结果 |
|---|---|---|
| `#[task]` | Task 记录与 lookup 的 schema version | `TaskLookupError::SchemaMismatch` |
| `#[event]` | 跨进程 Event 信封 | 接收侧丢弃并计入 `kxed_event_version_mismatch_total{identity}` |
| `#[dispatch]` | dispatch 请求帧 | 调用方收到错误，不执行 handler |
| `#[resident]` | owner 侧 Resident 调用帧 | `ResidentCallError::NotRegistered` |

这些规则合起来保证滚动升级期新旧定义不会互相错解。完整合同见 `docs/SPEC.md` 与 `docs/RESIDENT.md`。

## kind 的分配

`#[task]`、`#[dispatch]` 与 `#[resident]` 共用同一张 u16 kind 表，`kind` 必须大于 `kxed_fabric::KIND_RESERVED`（31）。0..=31 是框架保留区间且已占满。写入保留区间或与另一个声明碰撞的 kind 能编译通过，但进程启动时校验失败。

经 facade 或直接依赖 `kxed-task`、`kxed-resident` 时 `kind` 都可以省略，由 identity 派生；派生值碰撞时再显式指定。三个宏的 identity 取法不同，后果也不同：

- `#[task]` 的 identity 是 `module_path!()` 与类型名拼接，kind 派生实现在 `capabilities/task/src/identity/kind.rs`。移动源码文件时应保留任务类型的 Rust module path。移动类型所属 module 会改变 identity，派生的 kind 也随之变化；显式 `kind = N` 只能固定 kind，不能保持持久记录和跨进程信封的 identity 兼容。
- `#[dispatch]` 的 identity 是 `module_path!()` 与函数名拼接，派生规则与 `#[task]` 相同。搬 module 或改函数名会同时改变 identity 与派生 kind，请求帧携带 identity，接收侧不匹配就拒绝，滚动升级期新旧进程互相调用失败；显式 `kind = N` 同样不能保持 identity 兼容，需要兼容时保留 module path 与函数名。
- `#[resident]` 的 identity 只是 `NAMESPACE`，与类型所在 module 无关。搬家不影响归属。

`#[dispatch]` 生成的公开入口只保留 `doc`、`deprecated`、`must_use` 与 lint 属性，其余属性作用于执行函数体。`#[tracing::instrument]` 未写 `name` 时，span 名补为原函数名，本机与远端执行一致。

API 文档：https://docs.rs/kxed-macros
