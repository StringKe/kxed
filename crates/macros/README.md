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

`#[event]` 与 `#[dispatch]` 都接受 `version = N`，从 1 起算、缺省为 1。

改动字段、参数或返回形状时必须显式抬升。跨进程 wire 按 identity 加 version 判定，对不上直接拒绝而不是按旧版本尽力解析。缺省值不会随定义变化自动抬升，`#[event]` 的注册入口也不接受 0。这两条合起来保证滚动升级期新旧定义不会互相错解。

## kind 的分配

`#[task]` 与 `#[resident]` 的 `kind` 必须大于 `kxed_fabric::KIND_RESERVED`（31）。0..=31 是框架保留区间且已占满。

经 facade 时 `kind` 可以省略，由 identity 派生。两个宏的 identity 取法不同，后果也不同：

- `#[task]` 的 identity 是 `module_path!()` 与类型名拼接，kind 派生实现在 `capabilities/task/src/identity/kind.rs`。移动源码文件时应保留任务类型的 Rust module path。移动类型所属 module 会改变 identity，派生的 kind 也随之变化；显式 `kind = N` 只能固定 kind，不能保持持久记录和跨进程信封的 identity 兼容。
- `#[resident]` 的 identity 只是 `NAMESPACE`，与类型所在 module 无关。搬家不影响归属。

直接依赖 capability crate 而不经 facade 时，两者都必须自己选一个值并保证进程内唯一。

API 文档：https://docs.rs/kxed-macros
