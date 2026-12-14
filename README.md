# kxed

用 Rust 写一个后端服务，编译成一个可执行文件。同一个函数可以处理 REST 和 RPC 请求。需要后台任务、定时调度或实时推送时，直接在应用里注册。

[文档](docs/README.md) · [教程](docs/guide/README.md) · [示例](examples/README.md) · [插件](crates/plugins/docs/README.md) · [crates.io](https://crates.io/crates/kxed)

## 快速开始

准备 Rust 1.98.1。只想运行现成服务，可以在仓库根目录执行 `cargo run --locked -p kxed-example-hello`，再按 [hello 示例](examples/hello/README.md) 验证。

下面从空项目写一个查询，分别用 REST 和 RPC 读取便签数量。只需本机的 8080 端口，无需数据库。

### 1. 创建项目

在仓库外执行 `cargo new my-backend`，进入 `my-backend`，替换 `Cargo.toml`。

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

### 2. 声明查询

将下列代码写入 `src/main.rs`。`public` 允许匿名调用，示例用固定值演示两种调用方式。

```rust
use kxed::prelude::*;

#[query(name = "notes.count", public, get = "/")]
async fn count(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

### 3. 验证结果

在项目目录运行 `cargo run`。等服务启动后，另开终端执行以下命令。两次请求都应返回 `1`。

```bash
curl -fsS -w '\n' http://127.0.0.1:8080/
curl -fsS -w '\n' -H 'Content-Type: application/json' -d '{}' http://127.0.0.1:8080/_rpc/notes.count
```

按 Ctrl+C 停止服务。接着可以[添加写接口和输入校验](docs/guide/02-procedures.md)，或[接入数据库](docs/guide/05-database.md)。

## 按任务查文档

| 要做什么 | 从哪里开始 |
| --- | --- |
| 选择请求、任务、事件或常驻对象 | [运行模型](docs/concepts/README.md) |
| 接入登录、缓存或搜索 | [插件清单](crates/plugins/docs/README.md) |
| 开发管理后台 | [Fly 教程](crates/livecell/docs/FLY-GUIDE.md) |
| 查配置、接口和错误 | [参考手册](docs/reference/README.md) · [常见问题](docs/guide/troubleshooting.md) |
| 部署或增加实例 | [部署](deploy/README.md) · [扩容](docs/how-to/SCALING.md) · [安全](SECURITY.md) |

当前处于 Alpha 阶段，升级前请查[变更记录](CHANGELOG.md)。公开接口、配置和集群协议可能变化。

[参与开发](CONTRIBUTING.md) · [报告漏洞](SECURITY.md#报告漏洞) · [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)
