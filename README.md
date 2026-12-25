# kxed

kxed 是 Rust 后端框架。用一个函数提供 REST 和 RPC，用同一个可执行文件运行 HTTP、WebSocket、TCP、UDP、后台任务和定时计划。部署多个副本时，可以按业务键安排房间、连接和任务。

[如何选能力](docs/reference/CAPABILITIES.md) · [教程](docs/guide/README.md) · [示例](examples/README.md) · [文档首页](docs/README.md) · [crates.io](https://crates.io/crates/kxed)

## 快速开始

准备 Rust 1.101.0 和 `curl`。要直接运行仓库里的项目，在根目录执行 `cargo run --locked -p kxed-example-hello`，再按 [hello 示例](examples/hello/README.md) 验证。

下面从空项目写一个查询，分别用 REST 和 RPC 读取便签数量。只需本机的 8080 端口，无需数据库。

### 1. 创建项目

在仓库外创建项目。

```bash
cargo new my-backend
cd my-backend
```

替换 `Cargo.toml`。

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.101.0"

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

`GET /` 走 REST，`POST /_rpc/notes.count` 按查询名调用同一个函数。如果两次结果不同，检查端口上的服务和[路由清单](docs/guide/04-commands.md#内建命令)。

按 Ctrl+C 停止服务。接着可以[添加写接口和输入校验](docs/guide/02-procedures.md)，或[接入数据库](docs/guide/05-database.md)。

## 按任务查文档

| 目标 | 上手 | 查规则 |
| --- | --- | --- |
| 接口和跨端调用 | [请求与订阅](docs/guide/17-procedure-streams.md) · [客户端生成](examples/rpc-clients/README.md) | [协议](docs/reference/README.md) · [独立端口](docs/guide/32-jsonrpc-listener.md) |
| 登录、授权和数据 | [账号](docs/guide/08-accounts.md) · [OAuth 服务端](examples/oauth-provider/README.md) | [插件与存储](crates/plugins/docs/README.md) |
| 异步任务与多实例 | [任务队列](docs/guide/10-tasks.md) · [多实例](docs/guide/16-cluster.md) | [运行模型](docs/concepts/README.md) · [失败与重试](docs/reference/SPEC.md#121-跨能力调用一览) |
| 管理后台和客户端 | [Fly 后台](crates/livecell/docs/FLY-GUIDE.md) · [前端工程](examples/web-spa/README.md) | [界面组件](crates/livecell/docs/SDUI.md) · [客户端与宿主](clients/README.md) |
| 上线和排错 | [部署](docs/how-to/OPERATIONS.md) · [常见问题](docs/guide/troubleshooting.md) | [配置键](docs/reference/CONFIGURATION.md#配置键) · [容量](docs/reference/LIMITS.md) · [安全](SECURITY.md) |

## 选择文档版本

当前处于 Alpha 阶段。仓库文档描述当前源码，[未发布记录](CHANGELOG.md#unreleased)中的接口可能还没有进入同版本号的发布包。使用 crates.io 时，按 `Cargo.lock` 中的版本选择对应 Git 标签。试用源码时按[升级指南](docs/how-to/UPGRADING.md)设置本地依赖，也可以直接[运行教程](docs/guide/README.md#怎么读)。

[参与开发](CONTRIBUTING.md) · [报告漏洞](SECURITY.md#报告漏洞) · [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)
