# 起点

本篇从空目录做出一个最小的 kxed 进程：一个 binary，一条 HTTP 路由。

## 写代码

kxed 固定使用 Rust `1.98.1`。在空目录里新建 `Cargo.toml`：

```toml
[package]
name = "guide-start"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`edition` 取 2024，`rust-version` 写 kxed 固定的版本。用 `cargo new guide-start` 建工程时，把生成的 `Cargo.toml` 换成上面的内容。

`src/main.rs`：

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

代码写 `use kxed::prelude::*;`，prelude 之外的名字写 `kxed::` 前缀，例如 `kxed::serde_json::json!`。应用只声明 `kxed` 一个依赖，Tokio、axum、serde 与 metrics 都从 facade 取用。

`App::new()` 是组合根。它自动装配 Task、Event、Resident 等内置能力和 HTTP、WebSocket 监听，应用不注册这些。`run()` 启动进程，等待 SIGINT 或 SIGTERM，然后走完整的逆序退出路径。

零配置下 HTTP 监听 `127.0.0.1:8080`，改端口见[配置](08-config.md)。`/healthz`、`/readyz` 和 `/metrics` 由框架保留，注册这三个路径会让启动失败。日志变量、`kxed::Result`、监听与 panic 策略这类进程级缺省行为见[配置参考的进程缺省行为](../CONFIGURATION.md#进程缺省行为)，跑通各篇不需要读。

## 验证

```bash run
cargo run
```

另开一个终端：

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期输出：

```text output
chat backend
ok
ready
```

## 依赖与 feature

kxed 还没有发布到 crates.io，依赖写成 [README 快速开始](../../README.md#快速开始) 里的 git 依赖。官方插件通过 feature 选入，写在 git 依赖上，例如 `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "session"] }`；全部官方插件的 feature 名与配置入口见 [官方插件总表](../../plugins/README.md)。

教程各篇只用 SQLite，不需要补丁表。换成 PostgreSQL 或 MySQL 的 feature 时要照抄 [依赖补丁](../../README.md#依赖补丁)的 `[patch.crates-io]`，漏掉时编译报 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`。各篇用到的 feature 写在该篇自己的 `Cargo.toml` 里。

## 参考

- [配置参考的进程缺省行为](../CONFIGURATION.md#进程缺省行为)
- [官方插件总表](../../plugins/README.md)
