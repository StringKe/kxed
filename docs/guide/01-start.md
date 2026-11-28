# 第一个应用

本篇从空目录搭建一个最小的 kxed 服务，编译出单个可执行文件并提供一条首页路由。跑通后你将得到一个监听本机 `8080` 端口、自带存活与就绪检查接口的后端进程。

```mermaid
flowchart LR
    bin["单个可执行文件"] -->|"cargo run"| srv["监听 127.0.0.1:8080"]
    srv --> biz["GET / -> 业务路由 index"]
    srv --> probe["GET /healthz · /readyz -> 内置探针"]
    bin -->|"cargo run -- --help"| cli["内建运维命令与配置检查"]
```

## 创建最小工程

开始前请确认本机已通过 [rustup](https://rustup.rs/) 安装 Rust `1.98.1` 或更新的稳定版。创建一个空目录进入。

新建 `Cargo.toml`：

```toml
[package]
name = "guide-start"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.2-alpha"
```

如果你习惯先跑 `cargo new guide-start` 初始化目录，请直接用上面的内容替换生成的 `Cargo.toml`，确保 `edition` 为 `2024`。默认配置不连外部数据库，只需要声明 `kxed` 这一个依赖。

接着新建 `src/main.rs`：

```rust
use kxed::prelude::*;

#[kxed::main]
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

这段最小代码包含三个日常开发都会用到的基础写法：

- `use kxed::prelude::*;` 一次性引入路由、请求提取器和常用宏，写业务代码不用到处拼长路径。
- `#[kxed::main]` 是唯一的应用入口宏，负责初始化多线程异步运行时并识别命令行参数。
- `App::new().routes(..).run().await` 注册路由并启动监听，不写任何配置文件时默认监听 `127.0.0.1:8080`（改端口方法见 [配置](08-config.md)），收到 `Ctrl-C` 或停机信号时会等进行中的工作收尾后再退出。

## 验证

第一次运行 `cargo run` 需要下载并编译约 280 个依赖包，普通开发机大约耗时 1 分钟，后续改代码重新编译只需几秒。在工程目录启动服务：

```bash run
cargo run
```

保持这个终端运行，另开一个终端依次请求首页和两个健康检查接口：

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

三行输出分别对应：

- `GET /` 执行了上面的 `index` 函数，返回 `chat backend`。
- `GET /healthz` 是进程存活探针，只要进程还在运行就返回 `ok`。
- `GET /readyz` 是流量就绪探针，所有依赖准备就绪后返回 `ready`，容器编排平台可直接拿这两个路径做健康检查。

测试完成后在第一个终端按 `Ctrl-C` 即可停止服务。仓库里的 [examples/hello](../../examples/hello/README.md) 提供了同款示例，克隆仓库后可在根目录运行 `cargo run --locked -p kxed-example-hello` 直接体验。

## 固定工具链版本（可选）

kxed 仓库使用 Rust `1.98.1` 测试验证。如果团队希望所有开发机锁定完全一致的编译器版本，先安装该版本：

```bash
rustup toolchain install 1.98.1
```

再在工程根目录新建 `rust-toolchain.toml`，以后进入目录运行 `cargo` 时会自动切换到该版本：

```toml
[toolchain]
channel = "1.98.1"
```

## 按需开启官方插件

登录、安全限流、数据库、搜索等扩展功能都做成了可选的官方插件，需要哪个就在 `Cargo.toml` 的 `features` 里填上对应名字。例如同时开启安全防护与 Cookie 会话可写 `kxed = { version = "0.0.2-alpha", features = ["security", "session"] }`，全部可选功能见 [官方插件总表](../../crates/plugins/docs/README.md)。

## 常用开发约定

开始往下读后续教程前，记住下面三条规则能少走很多弯路：

- **直接复用内置库**：`tokio`、`axum`、`serde_json` 和 `metrics` 都挂在 `kxed::` 下直接导出（例如 `kxed::serde_json::json!`、`kxed::metrics::counter!`），通常不需要在 `Cargo.toml` 里重复添加这些依赖。
- **内置参数校验**：接口入参结构体直接派生 `prelude` 导出的 `#[derive(Validate)]` 即可做长度和范围检查，具体用法见下一篇 [Procedure](23-procedures.md)（复杂自定义校验见 [HTTP 参考的返回错误](../HTTP.md#返回错误)）。
- **避开系统保留路径**：`/healthz`、`/readyz` 和 `/metrics` 已被内置监控探针占用，自己的业务路由如果注册这三个路径会在启动时直接报错。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 `Address already in use` | 本机 `8080` 端口已被其他程序占用 | 关闭占用进程，或运行 `KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run` 换端口 |
| 编译提示不支持 `edition = "2024"` | 本机 Rust 工具链版本早于 `1.98.1` | 运行 `rustup update stable` 升级编译器 |
| 注册路由后启动直接拒绝 | 业务路由占用了 `/healthz`、`/readyz` 或 `/metrics` | 改用其他业务路径，监控探针已由框架自动提供 |

## 参考

- [SPEC 第 2 节](../SPEC.md#2-应用依赖和入口)：`prelude` 导出清单与各功能模块路径
- [配置参考的进程缺省行为](../CONFIGURATION.md#进程缺省行为)：零配置下的默认端口与目录约定
- [官方插件总表](../../crates/plugins/docs/README.md)：所有官方插件的 feature 名称与功能说明
