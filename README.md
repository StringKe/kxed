# kxed

kxed 是 Rust backend framework。HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident 可以写在同一份业务代码中，构建为一个 binary。

一个或多个进程使用相同 API。实例共享配置指定的执行资源，由框架发现成员、分发任务并协调有状态实体。普通网络请求在接入进程执行；增加实例不需要把 handler 改成节点调用。

## 快速开始

仓库使用 Rust `1.98.0`。应用可通过 `kxed` facade 使用默认组合，也可以直接依赖 capability 与 plugin crate。

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2021"

[dependencies]
kxed = "0.1"
```

在 `src/main.rs` 中注册 HTTP 路由：

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

首次运行生成应用自己的 `Cargo.lock`，后续构建保留并使用它：

```bash
cargo generate-lockfile
cargo run --locked
```

另开终端访问 `http://127.0.0.1:8080/`。`/healthz`、`/readyz` 和 `/metrics` 是框架保留的运维入口。

仓库内可直接运行同一示例：

```bash
cargo run --locked -p kxed-example-hello
```

继续编写 WebSocket、后台任务和有状态实体，见 [上手教程](docs/GUIDE.md)。

## 功能

| 能力 | 用途 | 详细说明 |
| --- | --- | --- |
| HTTP、WebSocket、TCP、UDP | 网络请求与长连接，复用 axum、Tokio 和自定义 framing | [公开协议](docs/SPEC.md#5-http-和-websocket) |
| Task、Cron、Map、MapReduce | 即时、延时、周期与分片任务，持久状态、重试、取消和恢复 | [Task](capabilities/task/README.md) |
| Result dispatch | 在执行进程完成类型化函数并返回结果 | [运行模型](docs/MODEL.md) |
| Event、Presence | 进程订阅、连接定位、用户推送和主题广播 | [capabilities](capabilities/README.md) |
| Resident | 按业务 ID 定位串行执行的有状态实体 | [Resident](docs/RESIDENT.md) |
| Livecell | Rust 定义 UI，浏览器回传事件并更新 HTML | [runtime](plugins/livecell/engine/README.md) |
| SDUI | 字段、表格、标准与游标分页、布局和动作组件 | [基础组件](plugins/livecell/sdui/README.md) |
| Fly | 独立 `kxed-livecell-fly` crate，组合 Resource、CRUD、关联和动作 | [应用层](plugins/livecell/fly/README.md) |
| Plugin | 生命周期、配置、资源管理和 HTTP pipeline | [Plugin 指南](docs/PLUGIN.md) |

官方集成包含 Security、Session、Auth、Authz、Cache、Redis、SeaORM 和 Search。默认不启用可选 feature；选入后由应用注册所需 plugin。feature 与配置入口见 [官方插件](plugins/README.md)。

```toml
[dependencies]
kxed = { version = "0.1", features = ["security", "auth", "authz", "session-memory", "livecell-fly"] }
```

## 多进程与数据

默认配置使用 loopback，适合直接运行单个进程。多实例部署配置可达的私网地址和 seeds，运行相同 binary。成员与路由属于内部 Fabric，业务 handler 不接收节点身份。

默认 Task assembly 持久化任务、Cron 和图执行状态。数据源由 `tasks.storage` 或 `App::task_store` 指定，共享数据库与 namespace 的实例自动分担工作。框架不按进程数量切换数据库；业务副作用由 handler 使用业务键保证幂等。配置见 [配置参考](docs/CONFIGURATION.md)，恢复语义见 [Task 存储协议](capabilities/task/STORAGE.md)。

Livecell 页面固定在 owner 进程，其他接入实例透明转发。owner 退出后从浏览器允许恢复的字段重挂。Rust 私有内存和进行中的上传不恢复。多实例上传需要共享存储，详见 [Livecell 合同](docs/LIVECELL.md)。

所有投递与退出等待都有容量或时间上限。具体保证见 [产品规格](docs/SPEC.md)，安全前提见 [SECURITY.md](SECURITY.md)。

## 文档与示例

- [文档索引](docs/README.md)：教程、合同、设计、配置和验证的统一入口。
- [示例目录](examples/README.md)：最小应用、完整 backend、插件与 Livecell 示例。
- [Fly 教程](docs/FLY-GUIDE.md)：从零编写 CRUD 应用。
- [部署指南](deploy/README.md)：Compose、EC2、Kubernetes 与可观测性。
- [贡献指南](CONTRIBUTING.md)：代码规范、测试和提交要求。

## 验证

完整本地门禁入口：

```bash
cargo xtask gate
```

门禁顺序与失败续跑方式见 [贡献指南](CONTRIBUTING.md#本地门禁)。性能阈值见 [性能与容量验收](docs/BENCH.md)，实际运行结果见 [验收记录](docs/verification/README.md)。历史结果只证明记录中的 revision。
